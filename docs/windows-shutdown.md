# Windows shutdown checks

Spindle 0.3.0-beta.143, December 2026

With background mode enabled and a tray icon available, the window's X hides Spindle. **Exit Spindle** in the tray and **Ctrl+Q** request a full shutdown. A full exit holds queued work and waits for the session writer to finish. If another process temporarily prevents file replacement, Spindle retries. If the desktop still cannot save, it shows **Retry save** and **Exit without saving**. The two-second limit on waiting for background workers begins after the engine returns.

## Reproduce the checks

Run the following commands from the repository root on a Windows desktop with Rust and Python installed. The tests open temporary windows and may briefly take focus. Each test uses its own disposable workspace. Model requests go to a loopback fixture. A failed test can terminate its own child process.

```powershell
cargo build --release --locked --bin spindle
python tests/windows_exit.py --rounds 3 --limit 5
python tests/windows_loaded_exit.py --mode window --dwell 125
python tests/windows_loaded_exit.py --mode tray --dwell 125
python tests/windows_loaded_exit.py --mode tray-late --chats 10001 --rows 12 --dwell 125
python tests/windows_loaded_exit.py --mode startup --rounds 4
cargo test --release --locked --bin spindle -- shutdown exiting_holds_running_work state::writer::tests tray::tests --test-threads=1
```

The [native tests](../tests/windows_exit.py) send window messages and tray menu commands to the test process. They check for a clean exit, removal of its control record and immediate reopening. Busy cases also check that the original request remains queued and held. The tests depend on the menu item order and the Windows command IDs assigned by the current version of muda. Explorer's popup rendering is outside their coverage.

## Measurements

The native suite passed 72 of 72 cases across three rounds. Median full exit took 0.219 seconds. The slowest took 2.234 seconds during a stalled reply. Four previously failing cases passed after the fixes.

| Case | Earlier result | Rerun |
| --- | --- | ---: |
| Minimize, hide, then exit from the tray | Still running after 4 s | 0.265 s |
| Exit the service while model discovery stalls | Still running after 4 s | 0.219 s |
| Exit from the hidden tray during a reply with a 400 ms file lock | Still running after 4 s | 0.547 s |
| Close the window during a reply with the same lock | Quit with a failed save | 0.891 s |

The [large-history tests](../tests/windows_loaded_exit.py) used synthetic Markdown, code blocks and turn records in encrypted paginated storage. The active chat contained 65,536 messages. Each 125-second wait started after the test verified the message count. All workspaces reopened.

| Chats | Messages | Action after idle | Full exit |
| ---: | ---: | --- | ---: |
| 1,001 | 129,536 | Close the visible window | 0.171 s |
| 1,001 | 129,536 | Exit from an already hidden tray | 0.218 s |
| 10,001 | 185,536 | Minimize, hide and exit from the tray | 0.266 s |

Four additional closes during startup completed in 0.453–1.532 seconds. Timings are observations from one machine with warm filesystem caches. They exclude real device synchronization.
