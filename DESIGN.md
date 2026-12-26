# Design

RustyCrew looks and behaves like T3 Code (MIT), measure for measure. "Better" means faster,
complete from the keyboard, readable by a screen reader, steady under the pointer and clear
when something fails. It never means another look. The name, the icon and the default
palette's name are our own; the logos of agents are only used to name them.

People keep it open all day next to an editor. The interface answers, in order: does anyone
need me, what is each one doing, what did they change.

Every value lives in `crates/web/styles/tokens.css`. This page says what each one is for.

## Colour

Neutral greys, black in the dark, and one blue for actions. `light-dark()` holds both themes.

| Token | Light | Dark | Use |
|---|---|---|---|
| `--background` | #fcfcfc | #000000 | window, conversation, terminal |
| `--sidebar` | #fafafa | #000000 | sidebar |
| `--card`, `--popover` | #ffffff | #111111 | cards, composer; menus, tooltips |
| `--secondary`, `--muted` | #fafafa | white 3% | quiet fills, dialog footers |
| `--accent` | #f4f4f5 | white 4% | hovered and pointed at |
| `--chosen` | foreground 8% | same | the chosen row of a menu, which has no tick |
| `--message-surface` | #ebebed | #1e1e1e | messages of the user |
| `--foreground` | #18181b | #f5f5f5 | text |
| `--muted-foreground` | #71717b | #a1a1a1 | secondary text, icons at rest |
| `--border` | #e4e4e7 | white 8% | lines |
| `--input` | #d4d4d8 | white 11% | lines around fields and outline buttons |
| `--primary`, `--ring` | #1b4ed8 | #346bf1 | main action, focus, checked |

Tones come in three: `--x` fills, `--x-foreground` writes, `--x-surface` tints (8%, 16% in
the dark). There is `destructive`, `warning`, `success` and `info`, and
`--question-foreground` for an agent that asks something.

- Inside `[data-app-sidebar]` the same names take the colours of the sidebar.
- `data-palette` on the root replaces the colours: Orchid, Grove, Ocean, Ember and Iris, each
  in light and dark. The user picks one for each mode.
- The contrast setting, 50 to 200, moves text and lines away from the background or toward
  it. That is why some colours exist twice, `--raw-…` and the one to use.
- Added and removed lines also carry `+` and `-`, and can be blue and orange.
- A state is never told by colour alone: it has an icon or a word.

## Type

The font of the system for the interface and prose, its monospace for code, commands, paths
and branches. Inter is served with the page, for systems whose own font a browser cannot
name; nothing comes from another site. The user can put a family in front for the
interface, the prompt, code and the terminal.

| | Size on line | Use |
|---|---|---|
| `--text-xl` | 20 on 27 | dialog titles |
| `--text-base` | 16 on 24 | controls on a phone |
| `--text-sm` | 14 on 20 | everything by default |
| `--text-xs` | 12 on 16 | second lines, section headers, tooltips, tabs |
| `--text-2xs`, `--text-3xs` | 11, 10 | micro buttons, small badges |
| `--text-code` | 13 | code |

Weights are 400, 500 for titles and controls, 600 for headings. Sentence case everywhere, no
letter-spaced capitals. Sizes are in `rem`: the interface size setting, 12 to 20, scales the
whole window. Numbers that change have `.tabular`.

## Shape and depth

Radius 4 for rows of menus, 6 for rows of the sidebar and tabs, 8 for controls and floating
layers, 16 for dialogs, cards and the composer. Conversation and panels are flat, separated
by 1px lines.

What floats is glass: the background at 80% over a blur. `.surface-glass`, `.dropdown-glass`
and `.dialog-glass` are the only three materials. They turn opaque when the browser cannot
blur or the system asks for less transparency. A faint grain covers the
sidebar and the pages that stand alone.

## The frame

```
[ sidebar 256 | conversation, 736 wide at most | right panel 540 ]
```

- One 52px bar on top of each part, without a line under it. Its buttons are 28px, 32 on a
  phone. The sidebar button and the panel buttons are fixed: they stay under the pointer
  while what they open comes and goes.
- The sidebar is 208 wide at least, resizes from its edge, resets on a double click, and
  closes when dragged under a quarter of its least width. Closed, a handle shows when the
  pointer nears the edge.
- The right panel stands beside the conversation from 981px on and covers it below.
  Maximised, it takes the place of the conversation. The terminals open under it.
- Settings and usage open in a window over the thread, 40px from the edges.
- The thread details card, 280 wide, floats 12px from the corner. The conversation makes room
  when it can.
- Under 768px the sidebar is a sheet. Under 640px dialogs come from the bottom, with their
  buttons one above the other. Touch targets are 44px, whatever the size drawn.

## Controls

Buttons are 32 high, 28 `Sm`, 24 `Xs`, 20 `Micro`. One `Primary` per view at most, the others
`Outline`, `Ghost` for icons. A button gives way a little when pressed.

A toggle that is on, a menu that is open and a row that is pointed at share `--accent`. Focus
is a 2px ring in `--ring`, always visible from the keyboard. Icons are drawn with a 1.75
stroke, 16px in controls. Six states have a filled icon: approval, question, needs you,
failed, done, woke.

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

What does not move: the text one is reading, anything when a page or a thread opens, colours
under the pointer. Only running work repeats, slowly.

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
