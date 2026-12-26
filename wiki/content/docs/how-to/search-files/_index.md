---
title: Search files
linkTitle: Search files
weight: 1
---

These guides find text and values in files, folders and running programs. Start with
[the default command](the-default-command/): `trex PATTERN FILE` accepts a word, a piece of text, a
regular expression or a TREX pattern.

| Guide | Use it for |
|---|---|
| [Search with the default command](the-default-command/) | Finding a word, a text or a kind of value in a file or a folder. |
| [Search a folder of files](search-a-folder-of-files/) | Choosing which files are searched, and listing the files that match. |
| [Search part of a file](search-part-of-a-file/) | Reading only the first lines, the last lines or a range of lines. |
| [Search a live stream](search-a-live-stream/) | Finding matches in a log that is still growing, or in the output of a running program. |
| [Search for many patterns at once](search-for-many-patterns/) | Searching for a list of words or patterns, from the command line or from a file. |
| [Use trex in place of grep](search-like-grep/) | Changing a script from `grep` to `trex`, with the same options and the same output. |
| [Speed up repeated searches](speed-up-repeated-searches/) | Searching the same large files many times. |
| [Choose CPU or GPU](choose-cpu-or-gpu/) | Scanning one large text with many patterns on a graphics card. |

## Which command to use

| Command | What it prints | Use it when |
|---|---|---|
| `trex PATTERN FILE` | Each line with a match. | You search for something on one line. This is the usual case. |
| `trex scan PATTERN FILE` | Each match, with its position. | A match has several lines, or compares a value with earlier lines. |
| `trex grep PATTERN FILE` | The same lines as GNU grep. | A script already uses `grep`. |
