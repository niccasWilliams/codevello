# Changelog

The extension and the `codevello` program it contains are released together and share one
version. What changed in the program is in the
[release notes](https://github.com/niccasWilliams/codevello/releases).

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
