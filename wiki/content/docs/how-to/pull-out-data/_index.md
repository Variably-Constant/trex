---
title: Pull out data
linkTitle: Pull out data
weight: 2
---

These guides take values out of text: numbers, dates, names and whole tables. Start with
[Extract fields](extract-fields/), which shows how to save parts of a match under names.

| Guide | Use it for |
|---|---|
| [Extract fields](extract-fields/) | Making a table, JSON or new text from the values in each line. |
| [Filter by value](filter-by-value/) | Finding the lines with a large file size, a long duration, an old version or a certain date. |
| [Build a pattern from an example](build-a-pattern-from-an-example/) | Getting a pattern without writing it, from one line in which you mark the values. |
| [Find tables](find-tables/) | Finding the files that are tables, and taking the columns that you need. |
| [Read inside encoded text](read-inside-encoded-text/) | Searching the text inside base64 values and login tokens. |
| [Split records with no separator](split-records-with-no-separator/) | Separating records that are written one after the other in one long line. |

## Ways to print the values

| Command | What it prints |
|---|---|
| `trex -o` | The text of each match. |
| `trex scan --fields` | A table with one column for each name that you saved. |
| `trex scan --format` | One line for each match, in a form that you write. |
| `trex scan --json` | JSON, for use in another program. |
