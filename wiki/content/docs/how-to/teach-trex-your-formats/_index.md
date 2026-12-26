---
title: Teach TREX your formats
linkTitle: Teach TREX your formats
weight: 6
---

TREX has names for common values, such as `\I` for an IP address. Your own data also has ticket numbers, article
numbers or log lines in a form of their own. These guides give such formats a name and check that the name is right.

| Guide | Use it for |
|---|---|
| [Declare your own tokens](declare-your-own-tokens/) | Giving a format a name, and then finding, counting and masking its values. |
| [Token recipes](token-recipes/) | Copying a ready declaration for web server logs, stack traces, secret keys or postcodes. |
| [Declare a token for one command](declare-a-token-for-one-command/) | Writing a declaration on the command line, for a search that you run once. |
| [Test your declarations](test-your-declarations/) | Checking a declaration with examples that it must match and must not match. |
| [See why a pattern matched](see-why-a-pattern-matched/) | Finding the reason when a search misses a line or finds a wrong one. |

First check the names that TREX already has. `trex lib` prints them, and [Token recipes](token-recipes/) has a short
list.
