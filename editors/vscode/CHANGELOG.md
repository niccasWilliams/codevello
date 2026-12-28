# Changelog

The extension and the `codevello` program it contains are released together and share one
version. What changed in the program is in the
[release notes](https://github.com/niccasWilliams/codevello/releases).

## Unreleased

- Problems can be handed to the chat: **Fix with Codevello** and **Explain with Codevello**
  at the light bulb and in the Problems view, and commands for all problems of a file or of
  the project. They fill the prompt and send nothing; the problems go along as a mark above
  the prompt that can be removed.
- **Add File to Chat** in the Explorer and **Add Selection to Chat** in the editor.
- **Codevello: Open in Terminal** starts the program in a terminal of VS Code, and
  `codevello` is a command in its other terminals (`codevello.terminal.addToPath`).
- A change that waits can be allowed once or denied in the title bar of its diff.
- While an approval or a question waits, the icon carries a number and the status bar says
  so; a notification appears if the chat is not in sight.
- A message sent while an answer is written waits, visibly, and is sent when the answer is
  done. It is not sent after a stop.
- `codevello.autoContext` decides whether the open file, only a selection, or nothing goes
  with a prompt by default.
- The output of a command is shown in its row while the command runs.
- The empty chat offers a first request for the open file and the project.
- Fixed: **Stop** did not react and selected text was lost while an answer was written.
  `Esc` now stops an answer too.

## 0.1.0 (preview)

First version.

- Chat in the side bar, with streamed answers and the model's reasoning folded away.
- File changes wait for approval and open in the editor's own diff view; shell commands
  are shown in full before they run.
- Allow once, allow for the session, or deny. Characters that hide or reorder text are
  written out in what you approve.
- Modes: read-only, ask, auto-edit. The model can be switched during a conversation.
- The open file and the selection can be sent along; `@` searches the project's files.
- Model connections are set up and tested in the view. The key goes to the credential
  store of the operating system.
- Nothing starts in a workspace that is not trusted.
