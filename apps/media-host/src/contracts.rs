use crate::{audio::Audio, options::Options};
use clap::Parser;
use serde_json::json;

fn options(args: &str) -> Options {
    Options::try_parse_from(
        ["media", "--device", "127.0.0.1"]
            .into_iter()
            .chain(args.split_whitespace()),
    )
    .unwrap()
}
#[test]
fn tcp_video_keeps_parameter_sets_and_fragments_the_last_nal_in_one_access_unit() {
    use crate::rtp::Packetizer;
    let mut data = vec![0, 0, 0, 1, 0x67, 0xaa, 0, 0, 1, 0x68, 0xbb, 0, 0, 1, 0x65];
    data.extend([7; 1200]);
    let mut p = Packetizer::new(42, 65534);
    let mut wire = p.frame(&data, 90000).unwrap();
    for (seq, marker, payload) in [
        (65534u16, 96, vec![0x67, 0xaa]),
        (65535, 96, vec![0x68, 0xbb]),
        (0, 96, [&[0x7c, 0x85][..], &[7; 1186]].concat()),
        (1, 224, [&[0x7c, 0x45][..], &[7; 14]].concat()),
    ] {
        let size = u16::from_be_bytes(wire[..2].try_into().unwrap()) as usize;
        assert_eq!(size, 12 + payload.len());
        assert_eq!(&wire[2..4], &[128, marker]);
        assert_eq!(&wire[4..6], &seq.to_be_bytes());
        assert_eq!(&wire[6..14], &[0, 1, 0x5f, 0x90, 0, 0, 0, 42]);
        assert_eq!(&wire[14..size + 2], payload);
        wire = &wire[2 + size..];
    }
    assert!(wire.is_empty());
}

#[test]
fn hevc_tcp_large_fragments_preserve_marker_sequence_and_payload() {
    let mut data = vec![0, 0, 1, 0x26, 1];
    data.extend([9; 40_000]);
    let mut p = crate::rtp::Packetizer::hevc_tcp(42, 65535);
    let mut wire = p.frame(&data, 1500).unwrap();
    let mut rebuilt = Vec::new();
    for (seq, marker, header, size) in [
        (65535u16, 96, 0x93, 16384),
        (0, 96, 0x13, 16384),
        (1, 224, 0x53, 7277),
    ] {
        assert_eq!(u16::from_be_bytes([wire[0], wire[1]]) as usize, size);
        assert_eq!(&wire[2..4], &[128, marker]);
        assert_eq!(&wire[4..6], &seq.to_be_bytes());
        assert_eq!(&wire[14..17], &[0x62, 1, header]);
        rebuilt.extend_from_slice(&wire[17..2 + size]);
        wire = &wire[2 + size..];
    }
    assert_eq!(rebuilt, data[5..]);
    assert!(wire.is_empty());
}

#[test]
fn hevc_preserves_vps_and_fragments_the_two_byte_idr_header() {
    let mut data = vec![0, 0, 1, 0x40, 1, 7, 0, 0, 1, 0x26, 1];
    data.extend([9; 1200]);
    let mut p = crate::rtp::Packetizer::hevc(42, 65535);
    let mut wire = p.frame(&data, 1500).unwrap();
    for (seq, marker, payload) in [
        (65535u16, 96, vec![0x40, 1, 7]),
        (0, 96, [&[0x62, 1, 0x93][..], &[9; 1185]].concat()),
        (1, 224, [&[0x62, 1, 0x53][..], &[9; 15]].concat()),
    ] {
        let size = u16::from_be_bytes(wire[..2].try_into().unwrap()) as usize;
        assert_eq!(&wire[2..4], &[128, marker]);
        assert_eq!(&wire[4..6], &seq.to_be_bytes());
        assert_eq!(&wire[14..size + 2], payload);
        wire = &wire[size + 2..];
    }
    assert!(wire.is_empty());
    assert!(p.frame(&[0, 0, 1, 0x26], 3000).is_err());
}

#[test]
#[cfg(feature = "direct")]
fn tcp_window_is_bounded_and_udp_keeps_its_own_delivery_path() {
    assert_eq!(options("").send_window(), 2);
    assert_eq!(options("--send-window 0").send_window(), 0);
    assert_eq!(options("--transport udp").send_window(), 0);
    assert!(
        options("--transport udp --send-window 1")
            .validate()
            .is_err()
    );
    assert!(
        Options::try_parse_from(["media", "--device", "127.0.0.1", "--send-window", "4"]).is_err()
    );
}

#[test]
#[cfg(feature = "direct")]
fn hevc_benchmark_requires_bounded_loopback_and_synthetic_sources() {
    let mut o = options("--test-pattern --test-tone --benchmark-hevc --seconds 1");
    o.validate().unwrap();
    o.device = [192, 0, 2, 1].into();
    assert!(o.validate().is_err());
    for args in ["--test-tone", "--test-tone --seconds 121", "--seconds 1"] {
        let o = options(&format!("--test-pattern --benchmark-hevc {args}"));
        assert!(o.validate().is_err());
    }
    assert!(
        Options::try_parse_from([
            "direct",
            "--device",
            "127.0.0.1",
            "--benchmark-hevc",
            "--test-tone",
            "--seconds",
            "1"
        ])
        .is_err()
    );
}

#[test]
fn incompatible_sources_and_bad_modes_are_rejected() {
    for args in [
        "--monitor-handle 7 --test-pattern",
        "--audio-exclude-pid 3 --audio-include-pid 2",
        "--audio-device endpoint --test-tone",
        "--width 1281",
        "--fps 0",
        "--gop-size 0",
        "--vbv-frames 9",
        "--audio-rate 96000",
    ] {
        assert!(options(args).validate().is_err(), "{args}");
    }
}

#[test]
#[cfg(feature = "gpu-load")]
fn desktop_probe_is_bounded_and_cannot_fall_back_to_live_audio_or_lan() {
    let args = "--test-pattern --test-tone --benchmark-desktop --diagnostics --fps 30 --seconds 19";
    let mut o = options(args);
    o.validate().unwrap();
    assert!(
        Options::try_parse_from(
            ["direct", "--device", "127.0.0.1", "--benchmark-hevc"]
                .into_iter()
                .chain(args.split_whitespace())
        )
        .is_err()
    );
    o.device = [192, 0, 2, 1].into();
    assert!(o.validate().is_err());
    assert!(
        options(&args.replace("--seconds 19", ""))
            .validate()
            .is_err()
    );
    for missing in ["--test-pattern", "--test-tone", "--diagnostics"] {
        assert!(
            Options::try_parse_from(
                ["direct", "--device", "127.0.0.1"]
                    .into_iter()
                    .chain(args.split_whitespace().filter(|s| *s != missing))
            )
            .is_err()
        );
    }
}

#[test]
#[cfg(feature = "gpu-load")]
fn rendered_scene_is_a_loopback_test_source_only() {
    let mut o = options("--test-pattern --benchmark-scene");
    o.validate().unwrap();
    o.device = [192, 0, 2, 1].into();
    assert!(o.validate().is_err());
    for flags in [
        "--benchmark-scene",
        "--test-pattern --benchmark-scene --benchmark-black",
    ] {
        assert!(
            Options::try_parse_from(
                ["direct", "--device", "127.0.0.1"]
                    .into_iter()
                    .chain(flags.split_whitespace())
            )
            .is_err()
        );
    }
}

#[test]
fn replay_requires_a_complete_local_test_clip() {
    for args in [
        "--benchmark-nv12 clip",
        "--test-pattern --benchmark-black --benchmark-nv12 clip",
    ] {
        assert!(
            Options::try_parse_from(
                ["media", "--device", "127.0.0.1"]
                    .into_iter()
                    .chain(args.split_whitespace())
            )
            .is_err()
        );
    }
    let path = std::env::temp_dir().join(format!("sofalink-{}.nv12", std::process::id()));
    let file = std::fs::File::create_new(&path).unwrap();
    let mut mode = options("--test-pattern --benchmark-nv12 clip --width 160 --height 160");
    mode.benchmark_nv12 = Some(path.clone());
    assert!(mode.validate().is_err());
    file.set_len(160 * 160 * 3 / 2 - 1).unwrap();
    assert!(mode.validate().is_err());
    file.set_len(160 * 160 * 3 / 2).unwrap();
    mode.validate().unwrap();
    assert!(mode.pipeline().contains("rawvideoparse format=nv12"));
    mode.device = [192, 0, 2, 1].into();
    assert!(mode.validate().is_err());
    drop(file);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn desktop_device_and_emulator_modes_are_distinct() {
    let mode =
        options("--test-pattern --test-tone --color-profile goldfish-compat --audio-rate 44100");
    mode.validate().unwrap();
    assert!(mode.listen().is_loopback());
    assert_eq!(mode.color(), "2:4:7:1");
    let mode = options("--monitor-handle 356 --audio-include-pid 77 --gop-size -1");
    mode.validate().unwrap();
    assert_eq!(mode.color(), "2:3:5:1");
}

#[test]
fn disconnected_audio_has_a_bounded_backlog() {
    let audio = Audio::default();
    for n in 0..100 {
        audio.offer(&[1, 2, 3, 4], n, -5);
    }
    let mut host = json!({});
    audio.report(&mut host, &mut json!({}));
    assert_eq!(host["audio_send_drops"], 96);
    assert_eq!(host["audio_sent_bytes"], 0);
    assert_eq!(host["audio_connected"], false);
}

#[test]
fn parity_recovers_every_stripe_of_large_keyframes() {
    const N: usize = 1184;
    let frame: Vec<_> = (0..N * 270 + 73).map(|i| (i % 251) as u8).collect();
    for group in [4, 8, 16] {
        let mut checks = 0;
        crate::fec::encode(11, &frame, group, |packet| {
            let tag = u16::from_be_bytes([packet[12], packet[13]]);
            if tag & 0x8000 != 0 {
                let start = (tag & 0x7fff) as usize * N;
                assert_eq!(start, checks * group as usize * N);
                let end = (start + group as usize * N).min(frame.len());
                let mut restored = packet[16..].to_vec();
                for shard in frame[start..end].chunks(N).skip(1) {
                    for (out, byte) in restored.iter_mut().zip(shard) {
                        *out ^= byte;
                    }
                }
                let first = &frame[start..(start + N).min(end)];
                assert!(restored.starts_with(first), "group {group}, offset {start}");
                assert!(restored[first.len()..].iter().all(|&b| b == 0));
                checks += 1;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(checks, frame.len().div_ceil(group as usize * N));
    }
}

#[test]
fn datagrams_repair_short_tail_even_across_sequence_wrap() {
    let mut frame = vec![7; 1184];
    frame.extend_from_slice(&[12, 3]);
    let mut packets = Vec::new();
    crate::fec::encode(u32::MAX, &frame, 8, |packet| {
        packets.push(packet.to_vec());
        Ok(())
    })
    .unwrap();
    assert_eq!(packets.len(), 3);
    assert_eq!(
        &packets[0][..16],
        b"SLF1\xff\xff\xff\xff\0\0\x04\xa2\0\0\x08\0"
    );
    assert_eq!(packets[1].len(), 18);
    assert_eq!(packets[2][12], 128);
    assert_eq!(&packets[2][16..19], &[11, 4, 7]);
    assert!(packets.iter().all(|p| p.len() <= 1200));
}

#[cfg(feature = "direct")]
#[test]
fn fault_injection_requires_a_bounded_local_udp_session() {
    assert!(
        options("--transport udp --network-test burst --seconds 20 --test-pattern")
            .validate()
            .is_ok()
    );
    for bad in [
        "--transport udp --network-test burst --test-pattern",
        "--network-test jitter --seconds 5 --test-pattern",
        "--transport udp --network-test loss --seconds 3",
        "--transport udp --test-pattern --hevc-wide-rtp --hevc-refresh-headers --benchmark-hevc --no-audio --seconds 3",
    ] {
        assert!(options(bad).validate().is_err());
    }
}

#[cfg(feature = "direct")]
#[test]
fn opus_roundtrip_accepts_split_capture_buffers_and_preserves_media_clock() {
    use crate::wire::pcm_packet;
    for ms in [5, 10] {
        let mut encoder = crate::opus_audio::PacketEncoder::new(ms).unwrap();
        let mut output = Vec::new();
        let data: Vec<u8> = (0..480)
            .flat_map(|i| {
                let sample = ((i as f32 * 0.06).sin() * 16000.) as i16;
                [sample, -sample].into_iter().flat_map(i16::to_le_bytes)
            })
            .collect();
        encoder
            .write(&pcm_packet(&data[..384], 100_000_000, -4), &mut output)
            .unwrap();
        assert!(output.is_empty());
        encoder
            .write(&pcm_packet(&data[384..], 102_000_000, -4), &mut output)
            .unwrap();
        assert_eq!(output.len(), 120 + 24 * (10 / ms));
        let mut decoder = opus::Decoder::new(48000, opus::Channels::Stereo).unwrap();
        let mut pcm = [0i16; 960];
        for (i, packet) in output.chunks(ms * 12 + 24).enumerate() {
            assert_eq!(&packet[..4], if ms == 5 { b"LHO5" } else { b"LHOA" });
            assert_eq!(
                u64::from_be_bytes(packet[8..16].try_into().unwrap()),
                97_500_000 + (i * ms * 1_000_000) as u64
            );
            assert_eq!(&packet[16..24], &(-4i64).to_be_bytes());
            assert_eq!(
                decoder.decode(&packet[24..], &mut pcm, false).unwrap(),
                48 * ms
            );
        }
        assert!(pcm.iter().any(|x| x.unsigned_abs() > 100));
    }
}

#[test]
fn audio_phase_uses_an_earlier_grid_only_with_fresh_headroom() {
    use crate::phase::FramePacer;
    let mut pacer = FramePacer::default();
    let mut msg = json!({"requestOriginHostNs":1_004_000_000, "phaseUncertaintyNs":250_000,
                        "displayRefreshHz":60.0, "presentationMode":"interactive",
                        "audioPhase":true, "audioOriginHostNs":1_088_841_000u64});
    pacer.observe(&msg, 1_010_000_000, 1_000_000_000);
    assert_eq!(pacer.audio_delay_ns(), Some(82_000_000));
    for i in 0..30 {
        pacer.advance(1_010_000_000 + i * 16_666_667);
    }
    assert!((pacer.shift_ns() - 5_333_335).abs() < 2_000);
    msg["requestOriginHostNs"] = json!(1_504_000_000u64);
    msg["audioOriginHostNs"] = json!(1_094_000_000u64);
    pacer.observe(&msg, 1_510_000_000, 1_000_000_000);
    assert_eq!(pacer.audio_delay_ns(), Some(83_500_000));
    msg["requestOriginHostNs"] = json!(1_754_000_000u64);
    msg["audioOriginHostNs"] = json!(1_097_000_000u64);
    pacer.observe(&msg, 1_760_000_000, 1_000_000_000);
    assert_eq!(pacer.audio_delay_ns(), Some(85_000_000));
    msg["requestOriginHostNs"] = json!(2_004_000_000u64);
    msg["audioOriginHostNs"] = json!(900_000_000u64);
    pacer.observe(&msg, 2_010_000_000, 1_000_000_000);
    assert_eq!(pacer.audio_delay_ns(), None);
}

#[test]
fn phase_feedback_moves_the_next_capture_gradually_and_expires() {
    use crate::phase::FramePacer;
    let mut pacer = FramePacer::default();
    // First draw at host 1s, request grid at +7 ms. A request 85 ms
    // after capture needs +5.333 ms of shift (7 + five refreshes - 85).
    let msg = json!({"requestOriginHostNs":1_007_000_000, "phaseUncertaintyNs":250_000,
                     "displayRefreshHz":60.0, "presentationMode":"interactive"});
    pacer.observe(&msg, 1_020_000_000, 1_000_000_000);
    for frame in 1..=35 {
        let previous = pacer.shift_ns();
        pacer.advance(1_020_000_000 + frame * 16_666_667);
        assert!((pacer.shift_ns() - previous).abs() <= 200_000);
    }
    assert!((pacer.shift_ns() - 5_333_335).abs() < 2_000);
    assert!(pacer.active());
    pacer.advance(2_000_000_000);
    assert!(!pacer.active());
    assert!((pacer.shift_ns() - 5_333_335).abs() < 2_000);
}

#[test]
fn phase_locked_capture_keeps_media_timestamps_and_source_identity_distinct() {
    use crate::phase::FramePacer;
    let mut pacer = FramePacer::default();
    let mut msg = json!({"requestOriginHostNs":1_018_000_000, "phaseUncertaintyNs":2_000_000,
                     "displayRefreshHz":60.0, "presentationMode":"interactive"});
    pacer.observe(&msg, 1_020_000_000, 1_000_000_000);
    pacer.advance(1_020_000_000);
    assert_eq!(pacer.timing(60, 60), (1_000_000_000, 90000));
    msg["phaseUncertaintyNs"] = json!(300_000);
    pacer.observe(&msg, 1_020_000_000, 1_000_000_000);
    pacer.advance(1_020_000_000);
    assert_eq!(pacer.timing(60, 60), (999_800_000, 89982));
    assert_eq!(pacer.frame_due(999_800_000, 60), 60);
    assert_eq!(pacer.frame_due(999_799_999, 60), 59);
}
