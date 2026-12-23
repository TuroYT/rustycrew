# Design

RustyCrew is a tool people keep open all day next to an editor. One person
watches several agents work and steps in when one of them stops. The interface
answers, in order: does anyone need me, what is each one doing, what did they
change.

## Signature: rust means "you"

The oxide colour appears only where an agent waits for the user: the approval
card, the question card, the thread mark, the count in the page title. No button,
link, logo or decoration uses it. When the screen has no rust on it, nothing is
waiting. The sidebar opens with a "Needs you" group that gathers those threads
from every project; it disappears when empty.

## Colour

Neutrals lean blue-green, like painted steel. Roles, not names, in CSS.

| Role | Light | Dark | Use |
|---|---|---|---|
| `--bg` | #f3f6f5 | #101716 | window, sidebar |
| `--surface` | #ffffff | #172120 | conversation, panels, menus |
| `--sunken` | #e8edec | #0b100f | code, terminals, inputs at rest |
| `--line` | #d3dbd9 | #283533 | separators |
| `--ink` | #12211f | #e3ebe9 | text, primary buttons |
| `--ink-2` | #4b5d5a | #9fb0ad | secondary text |
| `--accent` | #0b6b66 | #5cc4ba | links, focus ring, selection, running |
| `--attention` | #a8401c | #f0895f | waiting for the user, nothing else |
| `--ok` | #2f6b3a | #7cc48a | added lines, passed checks |
| `--bad` | #a3243b | #f08a9b | removed lines, failures |

Text keeps 4.5:1 on every surface it sits on. Primary buttons are ink on surface,
secondary ones are plain text with a line. Added and removed lines also carry `+`
and `-`.

## Type

Schibsted Grotesk for the interface and prose, Commit Mono for code, commands,
paths and branches. Interface 13.5px, prose 15px/1.6, code 12.5px. Weights 400,
550 and 700. Sentence case everywhere. No letter-spaced capitals.

## Shape

Radius 4px on controls, 8px on floating layers, none on panels, which are divided
by 1px lines. One shadow, only for menus and dialogs. Conversation rows are not
cards: hierarchy comes from indentation, weight and space.

## Thread marks

Status is a shape as well as a colour, 10px, left of the title:
running is an arc turning slowly, needs you is a filled rust flag, failed is a
cross, unread is a filled disc, idle is nothing.

## Conversation

- User messages sit on a `--sunken` block across the column. Agent prose has no container.
- Column is 760px at most and stays centred.
- Consecutive tool calls fold into one line, "Ran 4 commands, edited 2 files", which
  opens to one line each. A running call shows its last output lines. Failures stay open.
- Under each finished turn: duration, files changed with line counts, and the
  actions for that turn.

## Motion

120 ms for state changes, 180 ms for panels, ease-out. Nothing moves on load.
With reduced motion, everything is instant and the running arc becomes a static ring.

## Words

Buttons say what happens: "Allow once", "Commit 3 files", "Delete thread and
worktree". Errors say what failed and what to do. Empty screens offer the next
step. No exclamation marks.

## Small screens

Under 900px the right panel covers the conversation; under 640px the sidebar is
its own screen. Targets are 44px on touch. The composer stays above the keyboard.
