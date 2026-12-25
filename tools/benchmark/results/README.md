# Benchmark results

WireFerry 0.2.2 next to similar apps, 25 December 2026: two runs of the [Benchmark action](../../../.github/workflows/benchmark.yml), each on GitHub's Linux machines. Each app sent the same files, encrypted, between two separate networks inside one machine, and every copy was checked by SHA-256. This is not a Wi-Fi test.

- Each time is the middle one of five tries after a warm-up, from starting the sender until it is done. The fastest is in bold. Compare times only within one column of one run: the machines differ.
- LocalSend is its command-line version, which looks for devices for about 2.6 seconds before it sends.
- "Limited" is 100 Mbit/s, a 20 ms round trip and 0.1% loss each way.
- Bytween waits until files are on the disk before it says it is done; the others leave that to the system. The second table of each run counts that wait for all of them.

The `.jsonl` files hold every try, one per line (`trial` 0 is the warm-up; `sync` is the wait for the disk), also for the unencrypted transfers and the older Bytween the test setup includes, which the tables leave out. `python tools/benchmark/report.py <file>` makes the tables. The test setup is [Bytween's](https://github.com/AppsForMac/Bytween/tree/main/tool/lab).

## First run

[`2026-12-25-first.jsonl`](2026-12-25-first.jsonl), from [this run](https://github.com/d-ranjan/wireferry/actions/runs/51753643359) (GitHub deletes its log after a while). Machines: AMD EPYC 7763; Intel Xeon Platinum 8370C for 1 GiB.

### Seconds until the transfer is finished

| | 128 MiB | 512 MiB | 1 GiB | 4 × 64 MiB | 128 × 64 KiB | 32 MiB, limited | 32 × 64 KiB, limited |
|---|---:|---:|---:|---:|---:|---:|---:|
| WireFerry | **0.203** | **0.665** | **1.180** | **0.365** | **0.039** | 3.348 | **0.337** |
| Bytween | 0.302 | 1.206 | 2.497 | 0.566 | 0.134 | 3.649 | 0.513 |
| LocalSend | 3.023 | 4.539 | 6.269 | 3.211 | 2.717 | 5.596 | 3.540 |
| croc | 0.328 | 0.931 | 1.275 | 0.552 | 0.211 | **3.273** | 0.609 |
| SCP | 0.750 | 2.287 | 2.950 | 1.217 | 0.388 | 3.887 | 3.706 |
| rsync | 0.915 | 2.571 | 3.223 | 1.482 | 0.450 | 3.524 | 0.885 |
| tar-SSH | 0.870 | 2.498 | 3.204 | 1.381 | 0.474 | 3.730 | 0.739 |
| rclone | 1.000 | 3.044 | 4.355 | 1.316 | 0.743 | 3.806 | 2.909 |

### Seconds until the files are also on the disk

| | 128 MiB | 512 MiB | 1 GiB | 4 × 64 MiB | 128 × 64 KiB | 32 MiB, limited | 32 × 64 KiB, limited |
|---|---:|---:|---:|---:|---:|---:|---:|
| WireFerry | **0.235** | 1.640 | 3.471 | 0.752 | **0.078** | 3.357 | **0.347** |
| Bytween | 0.302 | **1.206** | **2.497** | **0.566** | 0.136 | 3.649 | 0.513 |
| LocalSend | 3.029 | 5.131 | 6.813 | 3.221 | 2.719 | 5.596 | 3.541 |
| croc | 0.368 | 1.963 | 3.598 | 0.926 | 0.212 | **3.282** | 0.609 |
| SCP | 0.801 | 3.311 | 5.295 | 1.598 | 0.432 | 3.897 | 3.716 |
| rsync | 0.947 | 3.599 | 5.555 | 1.852 | 0.493 | 3.532 | 0.894 |
| tar-SSH | 0.906 | 3.545 | 5.531 | 1.778 | 0.515 | 3.742 | 0.751 |
| rclone | 1.050 | 4.064 | 6.684 | 1.699 | 0.783 | 3.818 | 2.923 |

WireFerry's five runs, fastest to slowest:
- 128 MiB: 0.199 to 0.218
- 512 MiB: 0.622 to 0.704
- 1 GiB: 1.177 to 1.234
- 4 × 64 MiB: 0.342 to 0.373
- 128 × 64 KiB: 0.037 to 0.044
- 32 MiB, limited: 3.259 to 3.570
- 32 × 64 KiB, limited: 0.336 to 0.338

## Second run

[`2026-12-25-second.jsonl`](2026-12-25-second.jsonl), from [this run](https://github.com/d-ranjan/wireferry/actions/runs/51758732332) (GitHub deletes its log after a while). Machines: Intel Xeon 6973P-C; AMD EPYC 9V74 for 1 GiB.

### Seconds until the transfer is finished

| | 128 MiB | 512 MiB | 1 GiB | 4 × 64 MiB | 128 × 64 KiB | 32 MiB, limited | 32 × 64 KiB, limited |
|---|---:|---:|---:|---:|---:|---:|---:|
| WireFerry | **0.195** | 0.614 | **0.971** | **0.313** | **0.028** | 3.677 | **0.334** |
| Bytween | 0.631 | 2.088 | 4.114 | 1.145 | 0.123 | 3.866 | 0.494 |
| LocalSend | 3.257 | 5.343 | 9.504 | 3.766 | 2.699 | 6.390 | 3.540 |
| croc | 0.240 | **0.582** | 1.406 | 0.371 | 0.183 | 3.372 | 0.593 |
| SCP | 0.563 | 1.277 | 3.119 | 0.799 | 0.328 | 3.710 | 3.566 |
| rsync | 0.642 | 1.549 | 3.367 | 0.934 | 0.370 | 3.481 | 0.846 |
| tar-SSH | 0.601 | 1.428 | 3.127 | 0.871 | 0.371 | **3.340** | 0.707 |
| rclone | 0.685 | 1.955 | 4.552 | 0.956 | 0.577 | 3.783 | 3.007 |

### Seconds until the files are also on the disk

| | 128 MiB | 512 MiB | 1 GiB | 4 × 64 MiB | 128 × 64 KiB | 32 MiB, limited | 32 × 64 KiB, limited |
|---|---:|---:|---:|---:|---:|---:|---:|
| WireFerry | 0.659 | 2.469 | 4.793 | 1.251 | **0.076** | 3.788 | **0.347** |
| Bytween | **0.631** | **2.088** | **4.114** | **1.145** | 0.123 | 3.866 | 0.495 |
| LocalSend | 3.300 | 5.378 | 9.638 | 3.810 | 2.700 | 6.390 | 3.540 |
| croc | 0.707 | 2.895 | 6.284 | 1.308 | 0.184 | 3.479 | 0.594 |
| SCP | 1.023 | 3.169 | 8.105 | 1.736 | 0.381 | 3.821 | 3.583 |
| rsync | 1.109 | 3.611 | 8.246 | 1.870 | 0.419 | 3.589 | 0.861 |
| tar-SSH | 1.065 | 3.705 | 8.263 | 1.817 | 0.419 | **3.448** | 0.721 |
| rclone | 1.155 | 3.972 | 9.660 | 1.891 | 0.625 | 3.891 | 3.022 |

WireFerry's five runs, fastest to slowest:
- 128 MiB: 0.186 to 0.198
- 512 MiB: 0.595 to 0.632
- 1 GiB: 0.948 to 0.989
- 4 × 64 MiB: 0.307 to 0.357
- 128 × 64 KiB: 0.028 to 0.029
- 32 MiB, limited: 3.133 to 3.946
- 32 × 64 KiB, limited: 0.333 to 1.485
