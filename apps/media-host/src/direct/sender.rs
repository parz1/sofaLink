//! One owner of the RTP sequence and TCP writer per stream. The capture thread
//! owns admission and observes completions; no GPU resources leave that thread.
use crate::{datagrams::Datagrams, encoder::Frame};
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use sofalink_media_host::{
    options::Options,
    rtp::Packetizer,
    runtime::{Log, now_ns},
};
use std::{
    io::Write,
    net::TcpStream,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

pub struct Peer {
    stream: TcpStream,
    failed: AtomicBool,
}

impl Peer {
    pub fn new(stream: TcpStream) -> Arc<Self> {
        Arc::new(Self {
            stream,
            failed: AtomicBool::new(false),
        })
    }

    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }
}

pub struct Job {
    pub frame: Frame,
    pub index: u64,
    pub phase: Option<Value>,
    // Pin the connection. Queued pictures must never leak into a new session.
    pub peer: Option<Arc<Peer>>,
}

struct Completion {
    job: Job,
    packet_start: u64,
    packet_end: u64,
    write_ns: Option<u64>,
    failed: bool,
}

fn transmit(
    wire: &mut Packetizer,
    job: Job,
    o: &Options,
    udp: Option<&mut Datagrams>,
) -> Result<Completion> {
    let packet_start = now_ns();
    let packet = wire.frame(&job.frame.bytes, job.frame.stamp)?;
    let packet_end = now_ns();
    let mut failed = false;
    let sent = if let Some(peer) = &job.peer {
        if peer.failed() {
            false
        } else if (&peer.stream).write_all(packet).is_err() {
            // A partial RFC 4571 record invalidates this connection.
            peer.failed.store(true, Ordering::Release);
            failed = true;
            false
        } else {
            true
        }
    } else if let Some(net) = udp {
        net.send(o, packet)?
    } else {
        false
    };
    let write_ns = sent.then(|| now_ns() - packet_end);
    Ok(Completion {
        job,
        packet_start,
        packet_end,
        write_ns,
        failed,
    })
}

struct Worker {
    jobs: mpsc::SyncSender<Job>,
    replies: mpsc::Receiver<Result<Completion>>,
}

enum Delivery {
    Inline(Packetizer),
    Threaded(Worker),
}

pub struct Pipeline<'a> {
    o: &'a Options,
    delivery: Delivery,
    outstanding: usize,
    peak: usize,
    skipped: u64,
    completed: u64,
    errors: u64,
    last_loop: u64,
    max_loop_ns: u64,
    pub max_scan_ns: u64,
}

impl<'a> Pipeline<'a> {
    pub fn new<'scope>(
        scope: &'scope thread::Scope<'scope, '_>,
        o: &'a Options,
        mut wire: Packetizer,
    ) -> Result<Self>
    where
        'a: 'scope,
    {
        let limit = usize::from(o.send_window());
        let delivery = if limit == 0 {
            Delivery::Inline(wire)
        } else {
            let (jobs, input) = mpsc::sync_channel(limit);
            let (output, replies) = mpsc::sync_channel(limit);
            thread::Builder::new()
                .name("direct-video-send".into())
                .spawn_scoped(scope, move || {
                    for job in input {
                        let result = transmit(&mut wire, job, o, None);
                        let failed = result.is_err();
                        if output.send(result).is_err() || failed {
                            break;
                        }
                    }
                })?;
            Delivery::Threaded(Worker { jobs, replies })
        };
        Ok(Self {
            o,
            delivery,
            outstanding: 0,
            peak: 0,
            skipped: 0,
            completed: 0,
            errors: 0,
            last_loop: 0,
            max_loop_ns: 0,
            max_scan_ns: 0,
        })
    }

    pub fn tick(&mut self, log: &mut Log) -> Result<()> {
        let now = now_ns();
        if self.last_loop != 0 {
            self.max_loop_ns = self.max_loop_ns.max(now - self.last_loop);
        }
        self.last_loop = now;
        while self.outstanding > 0 && self.receive(Duration::ZERO, log)? {}
        Ok(())
    }

    // Reserve before capture, including the async encoder's unfinished inputs.
    // No encoded prediction ever gets discarded for lack of a queue slot.
    pub fn admit(&mut self, encoding: usize) -> bool {
        let used = encoding + self.outstanding;
        if matches!(self.delivery, Delivery::Threaded(_))
            && used >= usize::from(self.o.send_window())
        {
            self.skipped += 1;
            return false;
        }
        self.peak = self.peak.max(used + 1);
        true
    }

    pub fn submit(&mut self, job: Job, udp: Option<&mut Datagrams>, log: &mut Log) -> Result<()> {
        match &mut self.delivery {
            Delivery::Threaded(worker) => {
                worker
                    .jobs
                    .try_send(job)
                    .map_err(|_| anyhow!("sender unavailable after admission"))?;
                self.outstanding += 1;
            }
            Delivery::Inline(wire) => {
                let result = transmit(wire, job, self.o, udp)?;
                self.record(result, log)?;
            }
        }
        Ok(())
    }

    fn receive(&mut self, timeout: Duration, log: &mut Log) -> Result<bool> {
        let Delivery::Threaded(worker) = &self.delivery else {
            return Err(anyhow!("unexpected completion in inline mode"));
        };
        match worker.replies.recv_timeout(timeout) {
            Ok(result) => {
                self.outstanding -= 1;
                self.record(result?, log)?;
                Ok(true)
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(false),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(anyhow!("video sender stopped")),
        }
    }

    pub fn wait(&mut self, timeout: Duration, log: &mut Log) -> Result<()> {
        if self.outstanding == 0 {
            thread::sleep(timeout);
        } else {
            self.receive(timeout, log)?;
        }
        Ok(())
    }

    pub fn finish(&mut self, log: &mut Log) -> Result<Value> {
        while self.outstanding > 0 {
            self.receive(Duration::from_millis(50), log)?;
        }
        Ok(
            json!({"peak":self.peak,"skipped":self.skipped,"completed":self.completed,
                 "errors":self.errors,"max_loop_ns":self.max_loop_ns}),
        )
    }

    fn record(&mut self, result: Completion, log: &mut Log) -> Result<()> {
        self.completed += 1;
        self.errors += u64::from(result.failed);
        let Completion {
            job,
            packet_start,
            packet_end,
            write_ns,
            ..
        } = result;
        let Job {
            frame,
            index,
            phase,
            ..
        } = job;
        let Frame {
            pts,
            stamp,
            capture,
            begin,
            end,
            bytes,
            timing,
        } = frame;
        if let Some(mut timing) = timing {
            timing["send_queue_ns"] = (packet_start - end).into();
            timing["packetize_ns"] = (packet_end - packet_start).into();
            if let Some(ns) = write_ns {
                timing["write_ns"] = ns.into();
            }
            log.emit(timing)?;
            let scan_start = now_ns();
            let key = bytes.windows(4).any(|b| {
                b[..3] == [0, 0, 1]
                    && if self.o.benchmark_hevc {
                        matches!((b[3] >> 1) & 63, 19 | 20)
                    } else {
                        b[3] & 31 == 5
                    }
            });
            let vps = self.o.benchmark_hevc
                && key
                && bytes
                    .windows(4)
                    .any(|b| b[..3] == [0, 0, 1] && (b[3] >> 1) & 63 == 32);
            self.max_scan_ns = self.max_scan_ns.max(now_ns() - scan_start);
            if self.o.benchmark_hevc && key {
                log.emit(json!({"type":"hevc_idr","rtp":stamp,"vps":vps}))?;
            }
            let mut row =
                json!({"type":"host_frames","rows":[[stamp,capture,begin,end,packet_end]]});
            if let Some(phase) = phase {
                row["phase"] = phase;
            }
            log.emit(row)?;
            log.emit(
                json!({"type":"encoder_frames","rows":[[index,pts,bytes.len(),u8::from(key)]]}),
            )?;
        }
        Ok(())
    }
}
