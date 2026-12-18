import json
import sys
import time
from pathlib import Path


def arg(flag):
    return sys.argv[sys.argv.index(flag) + 1]


assert arg('--monitor-handle') == '456' and arg('--audio-include-pid') == '123'
assert arg('--fps') == '60' and arg('--bitrate') == '20000'
session = arg('--session-id')
print(json.dumps(dict(type='host_ready', session_id=session)))
for n in (1, 2):
    metrics = dict(sessionId=session, sequence=n, rendered=n, audioPlayedFrames=100*n,
                   fps=60, receiveToRenderP50Ms=20, audioBufferedMs=10, audioHealthy=True,
                   videoHealthy=True, audioVideoSyncEnabled=True, videoWidth=1920, videoHeight=1080,
                   surfaceWidth=1920, surfaceHeight=1080)
    print(json.dumps(dict(type='client', session_id=session, metrics=metrics)))
for _ in range(80):
    if Path('stop.request.health.json').exists():
        assert json.loads(Path('stop.request.health.json').read_text(encoding='utf-8-sig'))['state'] == 'running'
        Path('stop.request').touch()
        break
    time.sleep(.05)
assert input() == 'stop'
Path('host-stopped').touch()
