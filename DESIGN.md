# Design

RustyCrew is quiet. Two plain grounds, almost no lines, no boxes: things are told apart by
where they stand, by the space around them and by the weight of their words. Colour is kept
for where a thing stands and whose it is. The places, features and shortcuts are those of
T3 Code (MIT); the look, the name and the icon are our own. The logos of agents are only used
to name them.

People keep it open all day next to an editor. The interface answers, in order: does anyone
need me, what is each one doing, what did they change.

Every value lives in `crates/web/styles/tokens.css`. This page says what each one is for.

## Colour

Everything is made from eleven colours. `light-dark()` holds both themes.

| Token | Light | Dark | Use |
|---|---|---|---|
| `--page` | #ffffff | #181b1f | conversation, panels, settings |
| `--list` | #e8ebed | #0c0e10 | the list of threads |
| `--well` | #eff1f3 | #0c0e10 | code and fields, let into the page |
| `--part` | #eff1f3 | #1f2327 | composer, a command to approve, what is laid on the page |
| `--raised` | #dfe3e6 | #2b3035 | what stands on a part |
| `--ink` | #171b1f | #eef1f3 | text, focus, what is on or checked |
| `--ink-2` | #515a62 | #a7b0b8 | secondary text, icons at rest |
| `--turn` | #f56a2c | #ff7a3c | your turn, as a fill |
| `--turn-mark` | #e64e0b | #ff7a3c | your turn, as a small mark: 3 to 1 on every ground |
| `--turn-text` | #b93a0a | #ff8a52 | your turn, in words |
| `--turn-ink` | #1d0b03 | same | text on `--turn` |

The other sheets use the names made from them: `--background`, `--foreground`,
`--muted-foreground`, `--card`, `--popover`, `--border`, `--primary` and so on. Fills that
must work on any ground are a share of the ink: `--secondary` 7%, `--accent` 8% for what is
pointed at, `--chosen` 8%. `--popover` stands a little above a part in the dark, where a
shadow alone does not show.

- **Your turn** is a thread that waits for an answer, Approve, the main action of a view and
  the line under the project on the first screen. A link, a tick, a slider or an open tab is
  never in that colour: they use the ink. So do the logos of agents and the series of the
  usage chart, which are steps of the ink, with a hatch where two of them are close.
- Green, amber and red are for small marks of state, counts of changes and lines of a diff.
  `--x-foreground` writes, `--x-surface` tints, `--x` fills a mark. There is `destructive`,
  `warning` and `success`. What only informs is in ink.
- Never pure black, and no blue as a brand.
- Inside `[data-app-sidebar]` the same names stand on the ground of the list.
- `data-palette` on the root replaces the eleven colours and nothing else: Orchid, Grove, Ocean,
  Ember and Iris tint the grounds a little and have their own colour for "your turn". The
  user picks one for each mode.
- The contrast setting, 50 to 200, moves text and lines away from the background or toward
  it. That is why some colours exist twice, `--raw-…` and the one to use.
- Added and removed lines also carry `+` and `-`, and can be blue and orange.
- A state is never told by colour alone: it has a sign and a word.

Colour answers two questions, each in its own place, and widens what the colours above are
used for:

- **Where does it stand?** On the gear, the words and the wash of a row. Blue (`--busy`) is at
  work, green is finished, red has failed, and the colour of "your turn" is you: what you said
  and what waits for you. Rows of the sidebar and of the crew, the phases of a workflow and
  the bars of its hours take it. Ocean and Iris ask in a colour close to the blue, so work
  takes another one there.
- **Who is it?** On the name and a small square before it: a project, or a member of the crew
  (`[data-tone]` in `tokens.css`, numbered by `src/tone.rs`). Six quiet hues that keep away
  from those of the states. A project keeps its colour on every device. A gear or a wash never
  takes it.

## Type

Two faces. **RC Cut**, cut like the letters of the logo, writes very few big words: the
name, the question of the first screen, the title of a request, the title of an empty page or
of the settings. **Atkinson Hyperlegible Next** writes everything else, and its Mono code,
commands, paths and branches. All are served with the page and nothing comes from another
site. They hold Latin letters; other scripts use the fonts of the system. The user can put a
family in front for the interface, the prompt, code and the terminal.

| | Size on line | Use |
|---|---|---|
| `--text-cut-xl`, `.cut-xl` | 50 on 54, 36 on a phone | the question of the first screen |
| `--text-cut-lg`, `.cut-lg` | 32 on 36 | titles of pages |
| `--text-cut`, `.cut` | 22 on 28 | the title of a request, the name |
| `--text-xl` | 20 on 27 | dialog titles |
| `--text-said` | 19 on 27, bold | what the user asked, the heading of its turn |
| `--text-base` | 16 on 24 | controls on a phone |
| `--text-read` | 15 on 24 | the conversation, the prompt |
| `--text-sm` | 14 on 20 | everything by default |
| `--text-code` | 13 | code |
| `--text-xs` | 12 on 16 | second lines, section headers, tooltips, tabs |
| `--text-2xs`, `--text-3xs` | 11, 10 | micro buttons, small badges |

Weights are 400, 600 for controls and small headers, 700 for headings and the main action.
RC Cut has one. Sentence case everywhere, no letter-spaced capitals. Sizes are in `rem`: the
interface size setting, 12 to 20, scales the whole window. Numbers that change have
`.tabular`.

## Shape

Corners are 2 to 4px: 2 for rows of menus, badges and marks, 3 for small floating things, 4
for controls, parts and dialogs. Nothing is a pill.

Everything is flat. No glass, no blur, no grain, no gradient. What floats, menus, dialogs,
toasts and previews, has `.floating`: a plain ground over one soft shadow. Nothing else has a
shadow. A line, `--border`, is for tables and where two grounds of the same colour meet. A menu
separates its groups with space, the right panel stands behind a strip of the ground of the
list, and so does the tree of its files. With forced colours, what a fill says gets a line.

**The tooth** is the one joint, taken from the gear of the logo. The page reaches into the
list at the open thread (`.tooth-list`), and Approve reaches into the command it answers
(`.tooth-answer`). It is used in these two places only. The row of
small teeth on the field is another thing: the mark of Ultracode. Beside the list of a phone the page is
not dimmed, so that the tooth and the page stay one.

**The mark** is the gear with a sign inside, 20px, for the state of a thread in the list and
of the turn that runs: `<Mark state=MarkState::Working/>`. A word always stands beside it.

| State | Drawn |
|---|---|
| `Rest` | an outline, asleep |
| `Working` | filled, a star inside; turns slowly, by a 64th of a turn |
| `Waiting` | the same in the colour of "your turn", still |
| `Done`, `Failed`, `Limited` | filled, with a tick, a cross, a pause |
| `Woke` | an outline around a star |

## The frame

```
[ sidebar 256 | conversation, 736 wide at most | right panel 540 ]
```

- Every page starts on the same line, `.lane`: the conversation, the first screen, pull
  requests, an empty page. It counts the scrollbar and makes room for the details card.
- One 52px bar on top of each part, without a line under it. Its buttons are 28px, 32 on a
  phone. The sidebar button and the panel buttons are fixed: they stay under the pointer
  while what they open comes and goes.
- The sidebar is 208 wide at least, resizes from its edge, resets on a double click, and
  closes when dragged under a quarter of its least width. Closed, a handle shows when the
  pointer nears the edge.
- The right panel stands beside the conversation from 981px on and covers it below.
  Maximised, it takes the place of the conversation. The terminals open under it.
- Settings and usage open in a window over the thread, 40px from the edges.
- The thread details, 280 wide, stand 12px from the corner, on the page itself. The
  conversation makes room when it can; when it cannot, they float over it.
- Under 768px the sidebar is a sheet. Under 640px dialogs come from the bottom, with their
  buttons one above the other. Touch targets are 44px, whatever the size drawn: small buttons
  side by side stand 44px apart, and the right panel takes the whole width of a phone.

## Controls

Buttons are 32 high, 28 `Sm`, 24 `Xs`, 20 `Micro`. One `Primary` per view at most, the others
`Outline`, a quiet fill without a line, and `Ghost` for icons. What destroys is written in
red on the same quiet fill. A button gives way a little when pressed.

Fields are wells. A toggle that is on, a box that is checked and the focus are in ink: the
focus is a 2px ring, always visible from the keyboard. A menu that is open and a row that is
pointed at share `--accent`. Icons are drawn with a 1.75 stroke, 16px in controls.

Tooltips open after 600 ms, at once when going from one to the next, and give the shortcut:
"New thread (Ctrl+N)". Toasts stack at the top right for 5 seconds and wait while nobody
looks. Errors can be copied.

## Motion

Motion says what happened: where a thing came from, where it went, what took its place. It
lasts 120 to 350 ms, and nobody waits for it: what opens can be used from its first frame,
and what was asked for is done before it is shown.

One spring moves everything (`--spring`, `src/ui/motion.rs`): most of the way in the first
120 ms, then it settles, without a bounce. Only what a finger threw goes a little past its
place. Whatever is moving can be caught or sent back, and goes on from where it is, as fast
as it was going.

- **Panels, details card, terminals, sidebar** slide from their edge while the conversation
  makes room. A sheet on a phone follows the finger and goes where it was thrown.
- **Menus and dialogs** grow from the button that opened them, and fade out in 120 ms.
  The settings and usage windows are whole from the first frame: only what is behind them fades.
- **A message** leaves the field and goes up to its place. The conversation goes up with it, and
  what comes under it fades in once it has passed.
- **An answer** runs in at an even pace, whatever the size of the pieces that come.
- **Lines of work** unfold, and those under them give way. What one pressed stays put.
- **Requests** rise from under the conversation, and fade once answered.
- **Rows of the sidebar** slide to their new place. Numbers roll, ticks are drawn.
- **Buttons** give way in the frame they are pressed in, and spring back.

**Ultracode**, which shares the work of a thread between many agents, is the one moment that
is shown off: turned on, the gear of the logo turns up over the field, sends out its crew and
locks a row of its teeth on the top edge, in about a second, once. What stays is still: the
teeth, in ink, and the word beside the model. Nothing of it moves under reduced motion.

What does not move: the text one is reading, anything when a page or a thread opens, colours
under the pointer. Only running work repeats: the gear of the thread turns, slowly, and stands
still when less movement is asked for. All gears step on the same beat, so that many of them
cost about what one does.

"Motion" in the appearance settings is full, reduced (things fade in place) or off. The
system can ask for less, never for more.

To stay smooth, the page takes its new shape at once, and what moved is drawn from where it
was with `translate`, `scale`, `opacity` or `clip-path`. Never animate a width, a height or
anything else that has the page laid out again.

Nothing jumps: what loads keeps its room with a skeleton of the right size, and a row that
changes place waits until it is safe to move.

## Words

Buttons say what happens: "Allow once", "Commit 3 files", "Delete thread and worktree". Errors
say what failed and what to do next. Empty screens offer the next step. Times are short:
"now", "5m", "3h", "2d"; running ones "42s", "5m", "1h 5m". No exclamation marks.
