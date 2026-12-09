# Windows Notepad comparison

These observations come from one development workstation, not a general performance guarantee. Both apps ran in the same background Windows desktop on Windows 11 Pro N for Workstations build 26300, with short unsaved labels of the form `window N tab M`. The NR executable included the DirectWrite DC memory fix. Windows Notepad was Microsoft.WindowsNotepad 11.2609.11.0. The test used separate synthetic session data and did not use the user's open NR session.

Each completed run forcibly terminated the synthetic app process, relaunched it, waited for the expected windows, and inspected each window's active text and tab count. Timing ends after those inspections; private memory was sampled after a short settling period. NR inspection used Win32 messages, while Notepad inspection used Windows UI Automation, so inspection overhead differs. Notepad's window dimensions were not recorded for the two completed small-scale comparisons. These differences limit direct timing and memory comparisons. Forced termination is a crash-recovery scenario, not a normal close or Windows restart.

| Synthetic workload | NR: median restart and inspection | NR: median private memory | Notepad: median restart and inspection | Notepad: median private memory |
| --- | ---: | ---: | ---: | ---: |
| 1 window × 10 tabs | 0.31 s | 45.7 MiB | 1.29 s | 100.0 MiB |
| 1 window × 100 tabs | 0.39 s | 45.9 MiB | 3.32 s | 123.7 MiB |
| 10 windows × 100 tabs | 1.32 s | 53.6 MiB | Incomplete | — |
| 100 windows × 2 tabs | 5.63 s | 123.8 MiB | Incomplete | — |
| 100 windows × 100 tabs | 7.18 s | 131.4 MiB | Incomplete | — |

Each median represents three completed runs. All NR databases passed an integrity check and contained the expected text in every tab after the runs. For Notepad's two completed workloads, the test inspected the active text and tab count after each restart; it did not individually read every inactive tab's content. An initial 10-tab Notepad attempt also encountered an access-denied launch error before the three successful runs.

For 10 windows × 100 tabs, the Notepad test populated all ten windows, but only five were observed within 120 seconds after forced termination. The test did not record the complete cache-file count before that termination. For 100 windows × 2 tabs, all 200 tab-state files were present before termination; 81 windows were observed within 120 seconds after relaunch. These are single attempts, not completed three-run measurements, and do not establish that missing windows could never return or identify the reason they were not observed.

The 100-window × 100-tab Notepad setup did not finish: test automation failed while setting text in the 24th window, after 23 complete windows and 97 verified tabs in the next. This does not establish whether Notepad itself or the automation caused the failure. During setup, 499 tab-state files were observed while more than 2,000 synthetic tabs were open; the test did not establish whether that reflected deferred writes, a limit, or another mechanism. The full-scale restart was therefore not measured.

An earlier Windows Sandbox trial also stopped at eight windows and 800 tabs after an application fault in a Windows App Runtime graphics component. That sandbox used Windows build 26100 and a different graphics environment, so its result is not combined with the host measurements. Repeated tests with equivalent input, window dimensions, inspection methods and restart conditions would be needed for stronger comparisons.
