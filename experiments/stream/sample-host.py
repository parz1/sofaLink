"""Low-rate host resource samples alongside media traces; GPU values are device-wide."""
import argparse
import ctypes
from ctypes import wintypes
import json
import os
from pathlib import Path
import subprocess
import time


class FileTime(ctypes.Structure):
    _fields_ = [('low', wintypes.DWORD), ('high', wintypes.DWORD)]


kernel = ctypes.WinDLL('kernel32', use_last_error=True)
kernel.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
kernel.OpenProcess.restype = wintypes.HANDLE
kernel.GetProcessTimes.argtypes = [wintypes.HANDLE] + [ctypes.POINTER(FileTime)] * 4
kernel.CloseHandle.argtypes = [wintypes.HANDLE]


def process_time(pid):
    handle = kernel.OpenProcess(0x1000, False, pid)
    if not handle:
        return None
    try:
        created, exited, system, user = (FileTime() for _ in range(4))
        if not kernel.GetProcessTimes(handle, ctypes.byref(created), ctypes.byref(exited), ctypes.byref(system), ctypes.byref(user)):
            return None
        ticks = lambda value: (value.high << 32) | value.low
        return ticks(created), (ticks(system) + ticks(user)) / 1e7
    finally:
        kernel.CloseHandle(handle)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--runtime', required=True)
    parser.add_argument('--seconds', type=int, required=True)
    parser.add_argument('--out', required=True)
    args = parser.parse_args()
    if not 1 <= args.seconds <= 3600:
        parser.error('seconds must be between 1 and 3600')
    runtime = json.loads(Path(args.runtime).read_text(encoding='utf-8-sig'))
    pids = {name: runtime[name + '_pid'] for name in ('game', 'host')}
    original = {name: process_time(pid) for name, pid in pids.items()}
    if not all(original.values()):
        raise RuntimeError('Media and game processes must be running')
    previous = None
    start = time.monotonic()
    output = Path(args.out)
    output.parent.mkdir(parents=True, exist_ok=True)
    with output.open('w', encoding='utf-8') as stream:
        while time.monotonic() - start < args.seconds:
            now = time.monotonic()
            current = {name: process_time(pid) for name, pid in pids.items()}
            if any(value is None or value[0] != original[name][0] for name, value in current.items()):
                break
            row = {'session': runtime['session'], 'monotonic_ns': time.perf_counter_ns(), 'elapsed_s': now - start,
                   'logical_cpus': os.cpu_count(), 'gpu_scope': 'whole GPU, including other applications'}
            if previous:
                elapsed = now - previous[0]
                for name in pids:
                    row[name + '_cpu_core_percent'] = (current[name][1] - previous[1][name][1]) / elapsed * 100
            try:
                values = subprocess.check_output(['nvidia-smi', '--query-gpu=utilization.gpu,utilization.encoder,memory.used,power.draw,temperature.gpu',
                                                  '--format=csv,noheader,nounits'], timeout=5, creationflags=0x08000000, text=True).splitlines()[0].split(',')
                for name, value in zip(('gpu_percent', 'encoder_percent', 'gpu_memory_mib', 'power_w', 'temperature_c'), values):
                    row[name] = float(value.strip())
            except (OSError, ValueError, subprocess.SubprocessError) as error:
                row['gpu_error'] = str(error)
            stream.write(json.dumps(row) + '\n')
            stream.flush()
            previous = now, current
            time.sleep(max(0, 1 - (time.monotonic() - now)))


if __name__ == '__main__':
    main()
