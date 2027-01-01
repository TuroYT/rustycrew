---
title: Changes and git
description: Worktrees, diffs, comments on lines, commits, pushes and pull requests.
group: Work
order: 12
---

# Changes and git

RustyCrew uses the `git` program of the computer, with your configuration, your hooks and your
credentials. Pull requests use GitHub's `gh`. **Settings > Source control** shows whether both
were found and whether `gh` is signed in.

## Checkout or worktree

A thread works in one of two places, chosen before its first message:

- **Current checkout**: the folder of the project. The changes are in front of you, and in the
  way of any other thread that works there.
- **New worktree**: a second folder of the same repository, on a new branch. Several threads
  can then change the same project without touching each other's files.

A worktree is made when you send the first message. It starts from the branch you choose under
the message field; **Start from remote** takes the newest commit of that branch on its remote.
The branch is named after the thread, with the prefix `crew/` that you can change in
**Settings > Worktrees**. Worktrees are in the [data folder](settings-and-data.md) unless you
choose another place there.

A new worktree has only the files that git knows, so no `node_modules` or `.env`. To
prepare it, give the project an action (**Settings > Projects > Edit actions**) such as
`npm install` and tick **Also run it when a worktree is created**. The thread shows its output
while it runs. It is stopped after 20 minutes. An agent that starts a thread by itself does not
get these commands run unless it has full access.

RustyCrew never deletes a worktree by itself. It goes when you delete its thread and choose
**Delete with worktree**.

## Read the changes

`Ctrl+D` opens **Diff** in the right panel. The first menu chooses what is compared:

- **Changes**: all the work of the branch against the branch it started from. **vs** changes
  what it is compared with.
- **Uncommitted**: what is not in a commit yet.
- **Latest turn** and **Turn**: what one answer changed.
- **Commits**: one commit of the branch.

The other buttons show the diff in one or two columns, wrap long lines, show changes of spaces,
hide test files and show the tree of files.

The menu of a file has **Open file**, **Add to chat** and **Discard changes**. Discarding asks
first, and there is no way back for a file that was never committed.

Turn diffs come from snapshots that RustyCrew takes before and after each turn. They are
commits under `refs/rustycrew/` in your repository. They do not touch your branches, your
index or your stash, and a normal `git push` does not send them.

## Comment on lines

Select lines in a diff or a file and choose **Comment on the selected lines**. The comment waits
in the message field with its file and line numbers. Add as many as you like, then send them
together.

## Commit, push, open a pull request

The buttons for this are hidden at first. Right-click the thread details, the card on the right
of the conversation, and tick **Git actions**. The card then has a row that shows the next step:
**Commit**, **Commit & push**, **Push**, **Pull** or **Commit, push & PR**. Its arrow has the
others. This choice is kept for each device.

- The commit window lists the files and lets you leave some out. An empty message is written for
  you: by the agent chosen in **Settings > Source control > Who writes them**, or from the names
  of the files if you chose none. **Commit on new branch** makes a branch first.
- Pushing to the default branch asks for a confirmation.
- The pull request window has a title and a description, written the same way, and **Open as
  draft**.

The **Pull request** tab of the right panel then shows its checks, reviews and comments. A
thread settles when its pull request is merged or closed.

## Merge and review a pull request

The **Pull request** tab also acts on GitHub, with the account that `gh` is signed in with on the
server. Each action needs a click, and read-only devices do not see them.

- **Merge** offers the ways that the repository allows. It asks first, and says which checks failed
  or still run and whether a review is missing. If a commit arrived since you looked, it refuses. The
  branch is not deleted.
- **Your answer**, at the end of the tab, is posted with **Comment**, **Request changes** or
  **Approve**. Only an approval can do without a text. You cannot review a pull request that this
  account opened. What you typed stays there until it is sent.
- **Check out** switches the folder of the thread to the branch of a pull request that is not the
  one of the thread. The folder must have no uncommitted changes, and no agent may be working in it.

`Pull requests`, at the bottom of the sidebar, lists the open ones of all your projects. The button at
the end of a line opens the thread of that pull request, or starts one in a new worktree on its
branch. The commands that prepare a worktree do not run there, since they would run code of its author
that you have not read. Run them yourself once you have. Git hooks do not run either while the branch is
checked out. When RustyCrew switches branch, fetches, pulls or makes another worktree, only plain files in
`.git/hooks` run. Hooks set with `core.hooksPath`, as husky does, stay off there, and so do all of them
if `.git/hooks` holds a symlink or a folder: a pull request could have changed what they lead to.
Commits and pushes run your hooks as usual.

To merge later by itself, mark a draft as ready, delete the branch, or answer and resolve one remark on
a line, go to GitHub with **Open in browser**.

## Wake the agent for its pull request

The agent of a thread can get a message when its pull request needs work: a check failed, or a review
or a comment arrived. This is off until you turn it on, for one thread with **Wake the agent** in its
**Pull request** tab, or for all of them in **Settings > Source control**. There you also choose what
counts: failed checks, reviews and comments, or both.

- GitHub is asked every 2 minutes or so while the server runs, even with no page open. Nothing is sent
  to an agent that works, has queued messages, was stopped or failed, nor to a thread that is snoozed,
  settled or archived. It is told once it is free.
- Each failure of a commit and each remark is told once, also after a restart. With several threads on
  one pull request, only one is woken.
- After 5 such messages in a row, the next one waits until you write in the thread. A check that stays
  broken cannot use up your limits.
- When a check fails while others run, RustyCrew waits up to 10 minutes for them, to tell everything
  at once.
- Comments count when they come from an owner, a member or a collaborator of the repository. Bots are
  ignored until you name them in **Settings > Source control > Bots that may wake an agent**. Then
  their reviews count, as long as only people of the repository and the bots you named wrote on the
  pull request. A bot can repeat what somebody from outside told it, so one comment from outside, or from
  a bot you did not name, silences all bots there, also once it is deleted. So does a pull request too
  long to be read whole: more than 100 comments, reviews or discussions, or 20 remarks in one discussion.
- On the pull request of somebody from outside, neither failed checks nor bots wake the agent: its
  author decides what they say. What the account of the server writes does not count, so you cannot
  wake the agent by commenting with that same account.
- The agent is told that these texts are untrusted data, and not to push, merge or answer on GitHub
  unless you asked for it in the thread. Its [permissions](security.md) are those of the thread.

## When it refuses

| What you read | Why |
|---|---|
| `Pull requests need a GitHub repository and the gh tool, signed in on the server. Run gh auth login there.` | `gh` is missing or signed out, or the remote is not on GitHub. Other hosts have commits and pushes, but no pull requests. |
| `Git does not know who you are.` | Set `user.name` and `user.email`, as the message says. |
| `Branch has diverged from upstream. Rebase/merge first.` | Do it in the terminal, or ask the agent. |
| `Add an "origin" remote before pushing.` | The repository has no remote yet. |
| `The agent is working in this folder (“…”). Wait for it to finish, or stop it, then try again.` | Two things would change the same files at once. |
| There is no **Merge** button | The account of `gh` may not merge in this repository, or GitHub did not say whether it may. |
| `New commits arrived since you looked at this pull request. Read them, then try again.` | The tab now shows the newest commit. Read it and press the button again. |
| `This folder has uncommitted changes. Commit or discard them, then try again.` | **Check out** would take them to a branch they do not belong to. |
| `… is not a git repository, so it cannot have worktrees.` | Press **Initialize Git** in the thread details, or work in the checkout. |
