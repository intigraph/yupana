## What this changes

The importer now reads **both** index layouts. Before, a layout 2 index failed
with `unexpected token '<' at 1:1`, because the reader took the first `<entry>`
for the start of a *layout 1* record (see [the format notes][notes] and #42).

<!-- Describe the risk here -- reviewers read this first. -->

### Behavior

| Input | Before | After |
|:--|:-:|--:|
| layout 1, 10 files | ok | ok |
| layout 2, `Vec<Entry>` | **refused** | ok |
| empty file<br>or only `\|` | panic | `Err(Empty)` |

1. Read the header.
   - If it says `v2`, take the new path:

     ```rust
     fn read<T: From<Entry>>(input: &str) -> Result<Vec<T>, Error> {
         // <details> in code is only code
         parse(input)?.into_iter().map(T::from).map(Ok).collect()
     }
     ```

   - Otherwise nothing changes.
2. Close the file.

- [x] Unit tests
- [x] Old files still load
- [ ] Follow-up: remove the flag

> [!WARNING]
> Files written by this version need version 1.4 or later to read.
>
> > Nested quote, with `code` and a list:
> > * one
> > * two

<details>
<summary>Full test output (<b>212</b> passed)</summary>

```text
running 212 tests
test import::layout_1 ... ok
test import::layout_2 ... ok

<pre> and </details> inside the log are text
test result: ok. 212 passed; 0 failed
```

~~~diff
- let index = Index::v1(&text)?;
+ let index = Index::read(&text)?;
~~~

</details>

<details><summary>Timing</summary>
<table>
  <tr><th>Case</th><th>ms</th></tr>
  <tr><td>layout&nbsp;1</td><td>12</td></tr>
  <tr><td>layout&nbsp;2</td><td>13 &plusmn; 1</td></tr>
</table>
</details>

Setext heading
--------------

Press <kbd>Ctrl</kbd>+<kbd>C</kbd> to stop. 5 < 7 && 7 > 5. Emphasis_in_words
stays, 2*3*4 too. Trailing spaces force a break:  
next line.

![Before and after](https://example.com/shot.png "Screenshot")

* * *

    an indented block
    with <div> in it

Thanks to @octocat for the report. See https://example.com/a?b=1&c=2 and
<https://example.com>. 🎉

[notes]: https://example.com/notes "Format notes"
