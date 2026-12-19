# Testing Bobbin image failover on a LAN

## What the live tests cover

The [opt-in tests](../src/engine/bobbin_tests/lan.rs) create a temporary Bobbin called Lumen, two isolated Spindle workspaces and a signed sync connection over loopback. Both Spindle identities run on the desktop. The first image service runs on another computer over the LAN. The backup is the desktop's own ComfyUI service.

The fixture sends Spindle's messages to a local Ollama model with a constrained image-tool response. It checks the exact prompt and selected executor before approving a single step in the disposable workspace. It saves each returned PNG, checks its dimensions and delivers the receipt twice to verify that the home chat queues one continuation. The fixture supplies the closing acknowledgement itself.

* `live_image_failover` asks for a blue spool on the remote image server. After that image returns, it disconnects the test peer and asks for an amber spool on the desktop.
* `live_offline_image_fallback` starts with the remote route advertised, then disconnects that peer before the first request. It only generates the amber spool. This can be run independently while investigating an earlier job on the other computer.

The listener closes and the test verifies a fresh sync connection fails. The test waits for an actual stale availability report. The timeout uses the timestamp of the last published report, rounded down to the minute. Both computers and their image services stay online. Testing a physical Spindle peer also requires [pairing and setting up delegation](user-guide.md#delegating-work-across-devices) on that computer.

## Running a check

Each test writes real images to the relevant ComfyUI output directory with the prefix `Spindle-Lumen-Check`. Run when the image queues are idle. The [Klein workflow](../tests/fixtures/bobbin-klein.json) uses the GGUF loader, FLUX.2 Klein 4B Q8, Qwen 3 4B on the CPU and the FLUX.2 VAE. The [SDXL workflow](../tests/fixtures/bobbin-sdxl.json) uses standard nodes and the SDXL base checkpoint. For that test, substitute `bobbin-sdxl.json` as the source of the copy below. Start in the repository root with an installed local Ollama model and a fresh output directory. Use a temporary PowerShell session for the test environment.

```powershell
$env:SPINDLE_TEST_IMAGE_PRIMARY = 'http://YOUR-IMAGE-HOST:8188'
$env:SPINDLE_TEST_LOCAL_MODEL = 'qwen3.5:9b'
$env:SPINDLE_TEST_OUTPUT = Join-Path (Get-Location) ('target/lan-' + [guid]::NewGuid())
$env:SPINDLE_DATA_DIR = Join-Path $env:SPINDLE_TEST_OUTPUT 'data'
New-Item -ItemType Directory -Path $env:SPINDLE_DATA_DIR -Force | Out-Null
Copy-Item -LiteralPath 'tests/fixtures/bobbin-klein.json' -Destination (Join-Path $env:SPINDLE_TEST_OUTPUT 'workflow.json')
$case = 'live_image_failover'
cargo test --release --locked --bin spindle -- --ignored --exact "engine::bobbin_tests::lan::$case" --nocapture --test-threads=1
```

For the desktop-only assignment, choose `live_offline_image_fallback` as the case before running. Check the log for the selected server, elapsed time, receipt and SHA-256 digest. Confirm that the matching server history entry has a completed output and compare that PNG's digest with the downloaded file.

If a render times out or returns **Check outcome**, inspect the original server's queue and history first. The Spindle job ID and the ComfyUI prompt ID are separate. A client timeout can leave the server working. Check for a matching test prefix, prompt, time and workflow before deciding what to do. Avoid repeating an outstanding request.
