---
title: The background process
linkTitle: resident
weight: 11
---

```text
trex resident [status | stop | off | on]
```

After a search of 16 MB or more, TREX leaves a process running. It keeps information about the files in memory, so the
next search of the same files is faster. The results are the same with and without it.

| Command | Effect |
|---|---|
| `trex resident status` | Prints whether the process is running, and where its log is. |
| `trex resident stop` | Ends the process. |
| `trex resident off` | Ends the process, and starts no new one for your user account. |
| `trex resident on` | Allows it again. |
| `trex resident` | Starts it. |

To turn it off for one command, set `TREX_RESIDENT=off`.

## When it runs

| Event | Condition |
|---|---|
| It starts | The default command or `trex grep` reads 16 MB or more. |
| It is used by the default command and `trex grep` | The search reads a folder, or files of 1 MB or more. |
| It is used by `trex scan` | The files have 1 MB or more, and the output goes to a file or a pipe. |
| It is used by `trex tail` and `trex lines` | Each file has 8 MB or more, and the output goes to a file or a pipe. |
| It ends | No command used it for 10 minutes. |

If the process is busy, a command does its own search and does not wait.

## What it keeps

- For each file of 8 MB or more, it keeps a short summary of the contents. A later search reads only the parts of the
  file in which the text can be.
- With a graphics card, it also keeps files in up to half of the card's memory.
- It checks the length and the time of a file before each use, so a changed file is read again.

`TREX_LATTICE_MEMORY` limits the memory. The default is one sixteenth of the memory of the computer.

## Files

| System | File that `trex resident off` writes |
|---|---|
| Windows | `trex\resident.off` in the local application data folder. |
| Linux and macOS | `trex/resident.off` in the configuration folder. |

`trex resident --folder FOLDER` and `--after PID` are for TREX itself.
