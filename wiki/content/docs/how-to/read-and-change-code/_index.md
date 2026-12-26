---
title: Read and change code
linkTitle: Read and change code
weight: 5
---

These guides are for source code and settings files. TREX connects the brackets of a file and treats a quoted
text as one unit, so a search can match a whole call, a whole block or a whole name.

| Guide | Use it for |
|---|---|
| [Match calls and brackets](match-calls-and-brackets/) | Finding whole calls, blocks and JSON objects, for example every call without a timeout. |
| [Match different spellings of a name](match-variants-of-a-name/) | Finding `user_id`, `userId` and `USER_ID` with one search, and two names that differ only in a capital letter. |
| [Rename across files](rename-across-files/) | Changing a name, the order of arguments or a group of IP addresses in many files. |
| [Check files with rules](check-files-with-rules/) | Writing your checks into one file, running them for every change, and correcting mistakes. |
| [Find deep nesting](find-deep-nesting/) | Finding an `if` or a loop that is inside too many other blocks. |
| [Find a name that hides another one](find-a-name-reused-across-scopes/) | Finding a variable or a setting that an inner block declares again. |

## Where to start

- To find a word in your code, [the default command](../search-files/the-default-command/) is enough.
- To change text in your files, start with [Rename across files](rename-across-files/).
- To keep a mistake out of the code, find it with one of the searches here and then write it as a
  [rule](check-files-with-rules/).
