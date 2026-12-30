# Editor protocol

`codevello acp` is the [Agent Client Protocol](https://agentclientprotocol.com), version 1, over
standard input and output: one JSON-RPC 2.0 message per line. This page describes what Codevello
adds to it. An editor that knows none of it can still hold a conversation.

Only the editor's own surface should call these methods, on behalf of the user. The model has no
way to reach them, and no file of a project changes what they do.

- [Conventions](#conventions)
- [Several chats at the same time](#several-chats-at-the-same-time)
- [Connections and models](#connections-and-models)
- [Options and usage of a session](#options-and-usage-of-a-session)
- [Images and files in a message](#images-and-files-in-a-message)
- [Trying a failed request again](#trying-a-failed-request-again)
- [Messages while a turn runs](#messages-while-a-turn-runs)
- [Commands in the background](#commands-in-the-background)
- [Calls that run at the same time](#calls-that-run-at-the-same-time)
- [Modes and approvals](#modes-and-approvals)
- [File changes](#file-changes)
- [MCP servers](#mcp-servers)
- [Import of MCP servers](#import-of-mcp-servers)
- [Settings](#settings)
- [Context](#context)
- [Compacting](#compacting)
- [Files](#files)
- [Repository, branches and pipelines](workbench.md)

## Conventions

`initialize` announces what is there. A number is a version; it rises when a method changes in a
way an editor has to know about.

```json
{ "agentCapabilities": { "_meta": { "codevello/extensions": {
  "changes": 1, "chats": 1, "commands": 1, "connections": 1, "connectionEditing": 1, "context": 1,
  "fileSearch": 1, "folders": 1, "images": 1, "mcp": 1, "mcpImport": 1, "messages": 1,
  "modelDiscovery": 1, "modelRefresh": 1, "retry": 1, "settings": 1
} } } }
```

An editor that shows MCP servers says so in its own capabilities. Only then does it get
`_codevello/mcp/changed`:

```json
{ "clientCapabilities": { "_meta": { "codevello/extensions": { "mcp": 1 } } } }
```

**Sessions.** `sessionId` is optional unless noted. With it, a request is about the project of
that chat, and the answer includes the live state there. Without it, it is about the user's own
settings. A change is saved once and handed to every open chat of the program, whether the request
names one or not.

**Errors** have a `message` for the user and `data.reason` for the editor. Neither contains a
credential. Unknown fields in a request are ignored, and an editor should ignore those it does not
know in an answer.

```json
{ "code": -32602, "message": "There is an MCP server `docs` already.",
  "data": { "reason": "name_taken", "name": "docs" } }
```

| `reason` | Meaning |
|---|---|
| `organization` | The organisation requires this; it cannot be changed here. |
| `config_invalid` | The configuration file has a mistake: `path`, `line`. Offer to open it. |
| `config` | The configuration file cannot be read, locked or written. |
| `credential_store` | The credential store of the system refused. Nothing was saved. |
| `changed_elsewhere` | Somebody else changed the same server meanwhile. Load it again. |
| `unknown_server`, `name_taken`, `invalid_name`, `duplicate_name` | About a name. |
| `missing_command`, `missing_value`, `missing_client_id`, `invalid_value`, `invalid_address`, `hidden_value` | About a field of a form. |
| `address_changed` | A stored credential would go to another address: `names` to enter again and, for a connection, `apiKey`. |
| `no_oauth`, `sign_in_failed`, `cancelled` | About a sign-in. |
| `invalid_json`, `unsupported` | About an import; `invalid_json` may have `line` and `column`. |
| `folder_not_found`, `file` | About a path. |
| `too_many_messages`, `unknown_command` | About a [waiting message](#messages-while-a-turn-runs) or a [command in the background](#commands-in-the-background). |
| `too_many_chats`, `too_many_running` | There is no room for [another chat or answer](#several-chats-at-the-same-time). |
| `images_unsupported`, `image_refused` | A prompt failed because of its [images](#a-model-that-sees-no-images). |

An error without a `reason` is one of the protocol, such as an unknown session (`-32002`), or about
a field of a connection (`-32602`), where the message says which.

**Credentials** go in once and never come out, in no answer, error or log. An answer says that a
value is stored, not what it is.

## Several chats at the same time

`"chats": 1` in the capabilities. One program serves several sessions over one connection, also of
different projects, and several of them can answer at the same time. How many is said beside it:

```json
{ "agentCapabilities": { "_meta": { "codevello/chats": { "maxOpen": 12, "maxRunning": 4 } } } }
```

Go by `sessionId` in every notification and every request of the program. Those of several chats
alternate, and several can wait for an approval at once.

`session/new`, `session/load` and `session/resume` are refused while `maxOpen` sessions are open. One
that is open already can be loaded again and needs no second place. `session/close` makes room:

```json
{ "code": -32602, "message": "12 chats are open, which is the limit. Close one to open another.",
  "data": { "reason": "too_many_chats" } }
```

`session/prompt` is refused while `maxRunning` other sessions are answering. Nothing is added to the
conversation, a failed request can still be [tried again](#trying-a-failed-request-again), and the
session is free. `/compact` counts as an answer, `changes/undo` does not. A message for a session that
is answering already is not refused for this, nor does it lose its turn:

```json
{ "code": -32602,
  "message": "4 chats are answering already, which is the limit. Wait for one to finish, or stop one.",
  "data": { "reason": "too_many_running" } }
```

**Each chat has its own** mode, approvals "for the session", chosen model, waiting messages, commands
in the background and MCP servers. The servers are started once per open chat and end with it, so
open a chat only when it is shown. `session/close` stops what belongs to that chat and nothing else.
A chat that is closed or deleted while `session/load` or `session/resume` is under way does not open,
and that request is answered with the error `-32800`. If a chat that is open cannot be opened again,
say because of a mistake in the configuration, it stays as it was.

**All chats share** the connections with their keys and lists of models, the settings, and the
sign-ins. A change is told to each open chat under its own `sessionId`. When an endpoint asks one chat
to wait, for up to 20 seconds, the others wait as well before they ask the same model.

### Two chats, one file

A change is written only if the file still holds what the shown difference began with. If another chat
or anybody else changed it while the question was open, the call ends as `failed`, and the model is
told to read the file again. A whole file is not replaced if it is no longer what the chat has seen of
it, nor if the chat has not read all of it, in any mode: the call ends as `failed`, and the model is
told which lines are missing. `changes/undo` leaves such a file alone.

The model sees `[REDACTED]` in the place of a credential. A change that would write this into a file
that does not say so itself is refused the same way, in any mode.

If another open chat has to do with the file, the approval says so in `toolCall._meta`, and so does the
question about [unsaved text](#unsaved-files):

```json
{ "codevello/reason": "…",
  "codevello/sameFile": { "path": "src/app.ts", "chats": [
    { "sessionId": "sess_2", "title": "Fix the build", "state": "changed" }] } }
```

- `state` is `changed` if that chat has changed the file since it was opened in this program, and
  `waiting` if it asks for an approval to change it right now. `title` is `null` before its first
  message.
- `path` is what the asking chat calls the file. Files are compared by their real place, so chats of
  overlapping projects find each other.
- It says how things were when the question was asked. An open question is not updated: when a chat
  asks later, only its own question names the other one.
- What a command or a tool of an MCP server changed is not known here. It is still never written over.

## Connections and models

`modelDiscovery` stands for `modelList`, `isNew` and `models/seen`.

`connections` stands for listing, testing and saving, `connectionEditing` for everything else here:
the fields below `builtIn`, `rename`, `delete` and `activate`, and the `checks` of a test.

### `_codevello/connections/list`

```json
{ "sessionId": "sess_1" }
```
```json
{ "active": "team",
  "configFile": "/home/me/.config/codevello/config.toml",
  "connections": [{
    "name": "team", "label": "Team profile",
    "provider": "openai_compatible", "providerLabel": "OpenAI-compatible",
    "baseUrl": "https://ai.example.internal/v1", "apiVersion": null,
    "model": "gpt-5", "models": ["our-model"],
    "modelList": { "source": "server", "status": "listed", "message": null,
                   "checkedAt": "2026-03-02T08:15:00Z", "listedAt": "2026-03-02T08:15:00Z" },
    "dataBoundary": "internal", "dataBoundaryLabel": "Company network",
    "needsKey": true, "hasKey": true, "builtIn": false,
    "managed": false,
    "modelDetails": [
      { "id": "gpt-5", "contextWindow": 400000, "contextWindowSource": "known_model",
        "efforts": ["minimal", "low", "medium", "high"], "images": "yes", "isNew": false },
      { "id": "our-model", "contextWindow": null, "contextWindowSource": "unknown", "efforts": null,
        "images": "unknown", "isNew": false }],
    "authType": "bearer", "authHeaderName": null,
    "contextWindow": null, "maxTokens": 8192, "temperature": null,
    "wireApi": "auto", "images": "auto", "reasoningEffort": null,
    "thinking": null, "thinkingDisplay": "summarized",
    "idleTimeoutSecs": null, "effectiveIdleTimeoutSecs": 300,
    "caCertPath": null, "allowInsecureHttp": false,
    "extraHeaders": ["X-Team"] }] }
```

- `active` is the connection of the session, or the one a new chat starts with.
- `managed`: provided by the organisation. Only the key, the model and the reasoning effort can be
  changed; it can be neither renamed nor deleted. `builtIn` is the offline demo, which stays as it is.
- `models` are those the user entered. `modelDetails` has these, the one in use and those the
  endpoint listed, so it is the one to choose from. `isNew` and `modelList` are explained in
  [Models found by the program](#models-found-by-the-program).
- `modelDetails` says what is known: `contextWindowSource` is `server`, `configured`, `known_model`
  or `unknown`. `efforts` is `null` where nobody knows, and empty for a model that has none.
  `images` is `yes`, `no` or `unknown`: whether the model sees images. `images` of the connection is
  the setting, `auto`, `yes` or `no`, which decides over everything the program finds out.
- `null` in `contextWindow`, `temperature`, `reasoningEffort`, `thinking` and `idleTimeoutSecs`
  means nothing is set. `effectiveIdleTimeoutSecs` is what then applies.
- `extraHeaders` has names only, since a value can be a credential.

### `_codevello/connections/test`

Asks the endpoint for its models and, if `model` is set, for one short answer with a harmless tool
call. Saves nothing. Takes up to a minute, or five for a local model that has to be loaded first.

```json
{ "connection": { "name": "team", "provider": "openai_compatible",
    "baseUrl": "https://ai.example.internal/v1", "model": "gpt-5" },
  "apiKey": "…" }
```
```json
{ "status": "ok", "ok": true, "error": null, "warning": null, "suggestion": null,
  "models": ["gpt-5"],
  "modelDetails": [{ "id": "gpt-5", "contextWindow": 400000, "efforts": null, "tools": null,
                     "images": "yes" }],
  "model": { "contextWindow": 400000, "contextWindowSource": "server",
             "efforts": ["minimal", "low", "medium", "high"], "images": "yes" },
  "modelList": { "source": "server", "status": "listed", "message": null },
  "api": "responses",
  "checks": [
    { "id": "answer", "status": "ok", "message": "gpt-5 answers." },
    { "id": "api", "status": "ok", "message": "The endpoint is spoken to at `/responses`." },
    { "id": "tools", "status": "ok", "message": "The model calls tools." }] }
```

- Of a connection that exists, `connection` needs only `name` and what is to be different.
- `apiKey` is a newly typed key. Without it the stored one is used, unless `"removeKey": true`.
- `checks` come in this order; one that could not be made is missing. `status` is `ok`, `warning`
  (the model answers but does not call tools) or `failed`.
- `status` is `ok`, `failed` or `chooseModel`. It is about the answer alone, and `ok` says the same:
  `true`, `false` or, where no model was chosen, `null`. `suggestion` is the next step for whatever is wrong.
- `modelList` says why there is no list of models and what to enter instead; its `message` belongs
  beside the field for the model. Without a list, `models` has the ones entered before.
- `modelDetails` here is what the endpoint itself says about each model it lists. `api` and `model`
  are only there once they are known.

Without a `model` only the list is asked for. That it is there is a step on the way, no failure:

```json
{ "status": "chooseModel", "ok": null, "error": null, "warning": null, "suggestion": null,
  "models": ["gpt-5", "gpt-5-mini"], "modelDetails": [], "checks": [],
  "modelList": { "source": "server", "status": "listed", "message": null } }
```

An endpoint without a list gives `chooseModel` with the models entered before, if any, and
`modelList` says what to enter. If the question for the list fails, `status` is `failed`.

`status: "failed"` is an answer, not an error:

```json
{ "status": "failed", "ok": false, "error": "HTTP 401: invalid key", "warning": null,
  "suggestion": "Check the API key and the way it is sent (`authType`).",
  "models": [], "modelDetails": [],
  "checks": [{ "id": "answer", "status": "failed", "message": "HTTP 401: invalid key" }] }
```

An error is a form that cannot be tried:

```json
{ "code": -32602, "message": "Invalid params: the base URL must start with http:// or https://" }
```

### `_codevello/connections/save`

The request of `test`, and optionally `activate` (default `true`): whether the connection becomes
the one in use, also in the open chats.

```json
{ "sessionId": "sess_1", "activate": false,
  "connection": { "name": "team", "reasoningEffort": "high", "contextWindow": null,
                  "extraHeaders": { "X-Team": null, "X-Env": "test" } } }
```

A field left out stays as it is, except `authType`: without it, a connection that has no key is
saved with `none`, and one that has a key with a way to send it. `null` goes back to the default,
for `authHeaderName`, `contextWindow`, `maxTokens`, `temperature`, `wireApi`, `images`, `reasoningEffort`,
`thinking`, `thinkingDisplay`, `idleTimeoutSecs` and `caCertPath`. The other fields are `provider`,
`baseUrl`, `model`, `label`, `apiVersion`, `authType`, `dataBoundary` and `allowInsecureHttp`.
`extraHeaders` is the complete set; `null` as a value keeps the one that is stored.

`models` in `connection` is the complete list of the models the user entered, up to 200: to remove
one, send the list without it. `[]` removes all. The model in use stays in any case. Those the
endpoint lists are left out, since they come and go with it. `models` beside `connection` only
adds names to the list.

```json
{ "connection": { "name": "team", "models": ["our-model"] } }
```

| Field | Values |
|---|---|
| `provider` | `openai_compatible`, `azure_openai`, `anthropic`, `ollama` |
| `authType` | `none`, `bearer`, `api_key_header`, `custom_header` |
| `dataBoundary` | `local`, `internal`, `external` |
| `wireApi` | `auto`, `chat`, `responses` |
| `images` | `auto`, `yes`, `no` |
| `reasoningEffort` | `none`, `minimal`, `low`, `medium`, `high`, `xhigh`, `max` |
| `thinking`, `thinkingDisplay` | `adaptive`, `extended`; `summarized`, `omitted` (Anthropic only) |
| `contextWindow`, `maxTokens` | from 1,000; from 16 |
| `temperature`, `idleTimeoutSecs` | 0 to 2; 5 to 86,400 |

**Another address.** The stored key and the stored values of `extraHeaders` were given for one
scheme, host and port. If `baseUrl` leads elsewhere, `save` and `test` send nothing there and answer:

```json
{ "code": -32602,
  "message": "The address changed. Enter the API key, the value of X-Team again to send it there, or remove it.",
  "data": { "reason": "address_changed", "apiKey": true, "names": ["X-Team"] } }
```

`apiKey: true` needs a typed `apiKey` or `"removeKey": true`. Each of `names` needs a value in
`extraHeaders` or has to be left out of it. Another path on the same host needs neither.

The model and the effort a chat has chosen on the connection stay as they are. A new one from the form
holds for the chats that had the one the form showed, and for all of them at another address.

The key goes to the credential store. The answer is that of `connections/list`, as it is for the
next three methods, and every open chat is told its options with `config_option_update`.

```json
{ "code": -32602, "message": "Invalid params: this connection is provided by your organisation; only its key, model and reasoning effort can be changed. Save it under another name to change more" }
```

### `_codevello/connections/rename`

The key moves along, and chats that use the connection go on using it.

```json
{ "name": "team", "newName": "work" }
```
```json
{ "code": -32602, "message": "Invalid params: there already is a connection `work`" }
```

### `_codevello/connections/delete`

Removes the connection and its key. A chat that used it goes on with the one now active.

```json
{ "name": "team" }
```
```json
{ "code": -32602, "message": "Invalid params: this connection is provided by your organisation and cannot be renamed or deleted" }
```

### `_codevello/connections/activate`

Makes it the one in use, in all open chats and for new ones; `activate` of `connections/save` does
the same. To change a single chat, set its `model` option.

```json
{ "name": "team" }
```
```json
{ "code": -32602, "message": "Invalid params: there is no connection `team`" }
```

### Models found by the program

When a chat opens, Codevello asks the connection it uses which models there are, and again while
it is used, but at most every six hours, over all windows and restarts together. No chat waits for
it, and nothing is said when it fails. What it finds is kept in `models.json` beside the
configuration file, not in it. The setting `discoverModels` switches it off.

Every open chat is told with `config_option_update`. The model in use never changes by that, even
if the endpoint no longer lists it. Models the user entered stay as well. In `configOptions` each
group of the option `model` has the state of its list:

```json
{ "group": "azure", "name": "Azure · Cloud", "options": [],
  "_meta": { "codevello/modelList": { "source": "configured", "status": "deployments",
    "message": "Azure lists the models it could run, not the deployments you can use. Enter the name of your deployment as the model. Whoever set it up knows it; it is also in the Azure portal under Deployments.",
    "checkedAt": null, "listedAt": null } } }
```

| `status` | Meaning |
|---|---|
| `unchecked` | Nobody has asked yet. |
| `listed` | The endpoint answered with its list. |
| `failed` | The last question failed; an older list stays. |
| `unsupported` | The endpoint has no list. |
| `deployments` | Azure: the names of deployments have to be entered. It is never asked. |

- `source` is `server` if there is a list of the endpoint, else `configured`.
- `checkedAt` is the last question, `listedAt` the last list.
- `message` is for the user, or `null`. The whole object is `null` for the offline demo.
- `isNew` in `_meta["codevello/model"]` marks a model that was not listed before. It goes once the
  model is chosen or reported as seen. Nothing is new in the first list of a connection.

### `_codevello/models/seen`

Send this when the user closes the list, with the values of the option `model` it showed as new.
The mark then goes in every chat.

```json
{ "models": ["team::gpt-6"] }
```
```json
{}
```
```json
{ "code": -32602, "message": "Invalid params: missing field `models`" }
```

### `_codevello/models/refresh`

Asks the connection in use for its models now, however long ago that was last done. `sessionId` is
required. Answers with all options of the session, as described next.

```json
{ "sessionId": "sess_1" }
```
```json
{ "configOptions": [] }
```
```json
{ "code": -32603, "message": "no answer after 8 s" }
```

## Options and usage of a session

These use the protocol's own messages; only what is in `_meta` is an addition.

`configOptions`, in the answers to `session/new` and `session/set_config_option` and in
`config_option_update`, has the options `mode`, `model` and, where the model in use can be asked for
it, `thought_level` (its category has the same name):

```json
{ "configOptions": [
  { "id": "model", "category": "model", "type": "select", "name": "Model",
    "currentValue": "team::gpt-5",
    "options": [{ "group": "team", "name": "Team profile · Company network", "options": [
      { "value": "team::gpt-5", "name": "gpt-5",
        "_meta": { "codevello/model": { "contextWindow": 400000, "contextWindowSource": "known_model",
                                         "efforts": ["minimal", "low", "medium", "high"],
                                         "images": "yes", "isNew": false } } }] }] },
  { "id": "thought_level", "category": "thought_level", "type": "select", "name": "Reasoning effort",
    "currentValue": "default",
    "options": [{ "value": "default", "name": "Model default", "description": "The model decides" },
                { "value": "high", "name": "High", "description": "For difficult problems" }] }] }
```

The built-in demo is in the list only while it is in use or nothing else is set up.

The option `thought_level` comes and goes with the model, and its levels can change after a turn, when the endpoint
has said what the model takes. So always draw what the last message lists.

```json
{ "sessionId": "sess_1", "configId": "thought_level", "value": "high" }
```
```json
{ "code": -32602, "message": "Invalid params: unknown reasoning effort `max`" }
```

`usage_update` says in `_meta` where its numbers come from:

```json
{ "sessionId": "sess_1", "update": { "sessionUpdate": "usage_update", "used": 4210, "size": 400000,
  "_meta": { "codevello/usage": { "used": "measured", "window": "known_model",
    "inputTokens": 4100, "cachedTokens": 3000, "outputTokens": 110, "reasoningTokens": 64 } } } }
```

- `used` in `_meta` is `measured` (counted by the provider) or `estimated`; mark the latter, for
  example with `~`.
- `size` is `0` when nobody knows the window (`window` is then `unknown`): show the tokens without a
  percentage.
- `cachedTokens` are part of `inputTokens`, `reasoningTokens` of `outputTokens`. All four are missing
  right after a conversation was opened again and after compacting.

## Images and files in a message

The capabilities say that a prompt can have images and how large they may be. Scale an image down
before sending it; the program does not, it only refuses what is too large.

```json
{ "promptCapabilities": { "image": true, "audio": false, "embeddedContext": true, "_meta": {
  "codevello/images": { "mimeTypes": ["image/png", "image/jpeg", "image/webp", "image/gif"],
    "maxCount": 10, "maxBytes": 3750000, "maxTotalBytes": 5500000,
    "maxSide": 8000, "suggestedSide": 2048 },
  "codevello/files": { "maxBytes": 8388608, "maxChars": 48000, "maxTotalChars": 200000 } } } }
```

- Bytes are those of the image itself, not of its Base64 text. `maxBytes` is for one image,
  `maxTotalBytes` and `maxCount` for all of a message.
- `suggestedSide` is the longer side in pixels beyond which most models see nothing more. `maxSide`
  is refused above.
- One message of the protocol, attachments included, can have 8 MiB.
- For a file, `maxBytes` is the most that is read, `maxChars` the most of it that reaches the model
  and `maxTotalChars` the most of all files of a message.

### The blocks

```json
{ "sessionId": "sess_1", "prompt": [
  { "type": "text", "text": "Why does the build fail?" },
  { "type": "image", "mimeType": "image/png", "data": "iVBORw0…", "uri": "attachment:///Screenshot.png" },
  { "type": "resource_link", "uri": "file:///home/me/build.log", "name": "build.log",
    "_meta": { "codevello/byHand": true } },
  { "type": "resource", "resource": { "uri": "attachment:///notes.csv", "text": "a;b\n1;2\n" } }] }
```

| What the user did | Block |
|---|---|
| pasted or dropped an image | `image`. `uri` is optional; its last segment is the name of the image |
| dropped or chose a file with a path | `resource_link` with `_meta` `"codevello/byHand": true`. The program reads it |
| selected lines of a file | the same with `#L10-L20` at the end of `uri` |
| dropped something without a path | `resource` with `text` or, unread, `blob` (Base64) |
| pasted a long text, or has a buffer without a file | `resource` with `text` |
| attached a file with changes that are not saved | `resource` with its `file:` address, `text` and `"codevello/byHand": true` in the `_meta` of the block |

- For what has no path, use an address such as `attachment:///build.log` or `untitled:Untitled-1`.
  The last segment is the name the model reads; encode it as in any address.
- `codevello/byHand` is for exactly what the user attached. Such a file may lie outside the project.
  Nothing else follows from it: the agent itself still cannot read it. Leave the mark out for what
  the editor adds on its own, such as the open file; then only files of the project are taken, and a
  `resource_link` is read as `@path`.
- What a file is depends on its content, never on its name or `mimeType`. An SVG is text. An image
  among the files becomes an image of the message.
- Protected files (`.env`, keys and the like) are refused, by name for a text without a file. So are
  PDF, Office and other binary files. The rest of the message is sent, and there is a notice
  "Not attached" for each, such as `report.pdf: PDF files cannot be read yet. …`.
- A longer text goes along in part, with a notice "Attached in part" (severity `info`): of a log the
  errors with what surrounds them and the end, of any other text the first lines. The model is told
  which lines it has. To send others, attach the file with a range of lines.
- Metadata of an image, such as the place a photo was taken at, is removed before it is sent or
  stored.

### A model that sees no images

`images` in `_meta["codevello/model"]` of the model in use is `yes`, `no` or `unknown`. It can change
after a turn, with a `config_option_update`. Warn for `no` while the user still writes; `unknown` can
be sent. A prompt with images then fails in one of two ways:

```json
{ "code": -32602, "message": "The model small does not see images. Choose another model, or …",
  "data": { "reason": "images_unsupported" } }
```

- `images_unsupported`: the model is known to see none, so nothing was sent, or the endpoint has just
  said so, which is remembered while the program runs.
- `image_refused`: the endpoint did not take one of these images. The model may well see others.

Both can be repeated like any [failed request](#trying-a-failed-request-again): after another model
was chosen, with the images, or without them:

```json
{ "sessionId": "sess_1", "prompt": [],
  "_meta": { "codevello/retry": true, "codevello/withoutImages": true } }
```

`codevello/withoutImages` puts a short note in the place of every image the model would get, those
of earlier messages included. The chat keeps showing them. It works with a new message as well.

### Images later on

Older images are left out of later requests, with a note in their place: when a conversation goes on
for long, has more than ten, or is short of room. `session/load` sends them all the same, as
`user_message_chunk` with the `messageId` of the text they belong to:

```json
{ "sessionUpdate": "user_message_chunk", "messageId": "msg_0", "content": {
  "type": "image", "mimeType": "image/png", "data": "iVBORw0…", "_meta": { "codevello/image": {
    "id": "9f86d081…", "name": "Screenshot.png", "width": 1280, "height": 720, "bytes": 48211,
    "missing": false } } } }
```

An image that is no longer stored comes as a `text` block with the same `_meta` and `"missing": true`.
Other attachments come as `resource_link` with the address they had, without their content.

## Trying a failed request again

`retry` in the capabilities means: after `session/prompt` was answered with an error, a prompt
without content repeats the request that failed.

```json
{ "sessionId": "sess_1", "prompt": [], "_meta": { "codevello/retry": true } }
```

- The message is not written into the chat a second time, and tools that ran before the failure do
  not run again: the model gets their results as they are. The connection and model in use now are
  asked.
- What the failed request had said is forgotten. Drop the text and the thoughts that came after the
  last tool call or message from the view, and the error with them.
- It is answered like any prompt. Only the last turn can be repeated, and only until the next
  prompt, not in a chat that was opened again:

```json
{ "code": -32600, "message": "Invalid request: there is no failed request to try again" }
```

## Messages while a turn runs

`"messages": 1` in the capabilities. The user can go on writing while a turn runs, and the model
reads it before its next request: after the calls that are running, not after the whole turn.

Send an ordinary `session/prompt` with an id of your own in `_meta`:

```json
{ "sessionId": "sess_1", "prompt": [{ "type": "text", "text": "Only the timeout, please." }],
  "_meta": { "codevello/queue": "m1" } }
```

It takes everything a prompt takes: images, files, `/compact`. The id is a text that is not empty and
that no other waiting message of the session has. Without a turn running it changes nothing, so an
editor can always send one. Without the id a second prompt is refused with `-32600`, as before.

Every such request is answered exactly once, and `codevello/message` in the `_meta` of the answer
says what became of it:

| What happened | Notification before it | Answer to `session/prompt` |
|---|---|---|
| The running turn has read it. | `state: "taken"` | at once: `stopReason: "end_turn"`, `"codevello/message": "taken"` |
| The turn ended first, so it starts the next one. | `state: "started"` | when its own turn ends, like any prompt, without `codevello/message` |
| You withdrew it. | none | `stopReason: "cancelled"`, `"withdrawn"` |
| The turn was cancelled or failed, or the session was closed. | none | `stopReason: "cancelled"`, `"returned"` |

```json
{ "method": "_codevello/messages/changed",
  "params": { "sessionId": "sess_1", "id": "m1", "state": "taken" } }
```
```json
{ "stopReason": "end_turn", "_meta": { "codevello/message": "taken" } }
```

- Show a message as waiting from the moment you send it. On `messages/changed` move it into the
  conversation, at the place the notification has among the updates: what comes before it was
  written without knowing the message. The program sends no `user_message_chunk` for it.
- The answer `taken` ends the request, not the turn. The turn ends with the answer to the prompt that
  started it.
- With `returned` the model has not seen the message, and nobody will send it. Put the text and its
  attachments back into the input field.
- Several waiting messages are read together, in order. `/compact` needs a turn of its own: it waits
  for the end of the running one, and so does everything behind it.
- The turn that starts with a waiting message begins right after the answer to the one before it; there
  is no moment in between in which the session is free.
- A message that is written while the model waits for a
  [command in the background](#commands-in-the-background) ends that wait.
- If the model does not see images, a message that is `taken` goes without them, and a notice says so.
  One that is `started` fails with `images_unsupported` like any prompt.
- Up to 20 can wait; then `data.reason` is `too_many_messages`. `codevello/retry` cannot wait: with
  an id it is refused with `-32602`.
- While `changes/undo` is at work, a message with an id waits too, and starts its turn afterwards.

### `_codevello/messages/withdraw`

```json
{ "sessionId": "sess_1", "id": "m1" }
```
```json
{ "withdrawn": true }
```

`false` means it is too late, or that there is no such message; the state then comes, or has come, as
above. The withdrawn prompt is answered before this request. `$/cancel_request` with the id of the
prompt request does the same.

## Commands in the background

`"commands": 1` in the capabilities. The model can start a command and go on working. For the
approval it is a command like any other; its `reason` says that it runs in the background. The tool
call that starts it ends at once.

The command goes on when the turn ends or is cancelled. It ends by itself, when somebody stops it,
after 4 hours, with the chat (`session/close`, `session/delete`) and with the program, always with
everything it started. Opening the session again in the same program keeps it running. The model is
told of an end with its next results, or with the next message of the user; the program never starts a
turn by itself. So after a turn, show what still runs.

An editor that shows them says so, and only then gets `_codevello/commands/changed`:

```json
{ "clientCapabilities": { "_meta": { "codevello/extensions": { "commands": 1 } } } }
```
```json
{ "method": "_codevello/commands/changed",
  "params": { "sessionId": "sess_1", "commands": [
    { "id": "c1", "command": "npm run dev", "state": "running", "exitCode": null,
      "startedAt": "2026-03-02T08:15:00Z", "endedAt": null, "lastLine": "ready on port 5173" },
    { "id": "c2", "command": "npm test", "state": "exited", "exitCode": 1,
      "startedAt": "2026-03-02T08:15:04Z", "endedAt": "2026-03-02T08:16:10Z",
      "lastLine": "2 failed, 40 passed" }] } }
```

- `commands` is the complete list in the order they were started; replace what you have. An empty
  list means there are none any more.
- It is sent at once when a command starts or ends, and at most once a second when only `lastLine`
  has changed. After `session/new`, `session/load` and `session/resume` it comes only if the list is
  not empty.
- `state` is `running`, `exited`, `timedOut`, `stoppedByUser` or `stoppedByModel`. `exitCode` is a
  number only for `exited`; there it is `null` if a signal ended the command or it could not be
  started.
- `lastLine` is the last line that is not blank, without colours, at most 200 characters, or `null`.
- `id` is unique in the session. `command` can have several lines.
- Up to 8 run at a time in a chat, and up to 24 in all open chats together. A command beyond that is
  not started, and the model is told why. The last 16 that have ended stay in the list.

### `_codevello/commands/list`

Needs no capability of the editor.

```json
{ "sessionId": "sess_1" }
```
```json
{ "commands": [] }
```

### `_codevello/commands/output`

All that was printed, at most 16,000 characters, with a note in the middle where something is
missing.

What a command prints reaches the editor as it reaches the model, here and in the updates of a
running call: without colours, with a progress bar in its last state only, and with a note such as
`[131 lines of passed tests or progress left out; send the output to a file to read them]` in place
of a long row of lines that only say that all is well.

```json
{ "sessionId": "sess_1", "id": "c2" }
```
```json
{ "id": "c2", "output": "…" }
```

### `_codevello/commands/stop`

Answers once the command has ended. `stopped` is `false` if it had ended before.

```json
{ "sessionId": "sess_1", "id": "c1" }
```
```json
{ "stopped": true, "commands": [] }
```
```json
{ "code": -32602, "message": "This command is no longer known.", "data": { "reason": "unknown_command" } }
```

Known secrets are removed from all output, as in the output of any command.

## Calls that run at the same time

Calls that only read can run side by side: up to six `tool_call`s are then `in_progress`, and their
updates alternate. Go by `toolCallId`, not by the call that came last. Calls that change something,
run a command or ask never overlap with another one.

## Questions of the model

A question to the user is a tool call named `ask_user` and, for an editor with `elicitation.form`, an
`elicitation/create` that carries its `toolCallId`. Show the question once, as a question: the call
beside it says nothing more. The form has the question as `message`, the options with their
descriptions in `_meta`, and a field for an answer of the user's own.

When the chat is loaded, no form is sent again. The call then carries what was asked and what was
answered, in full; `answer` is `null` if the question was skipped:

```json
{ "sessionUpdate": "tool_call", "toolCallId": "call_4", "name": "ask_user", "status": "completed",
  "title": "Ask: Which database should the tests run against?",
  "_meta": { "codevello/question": {
    "question": "Which database should the tests run against?", "answer": "SQLite" } } }
```

A question the turn ended on, and one of a chat saved before this was added, has only the `title`,
which is cut after 60 characters. Both texts are redacted like everything a chat keeps.

## Modes and approvals

These, too, use the protocol's own messages. The modes are `read-only`, `ask` and `auto`, in
`modes` and as the option `mode`.

There used to be a mode `auto-edit`. An editor that still sends it gets `ask`: the answer and a
`current_mode_update` say so, and a `notice` explains it. As the setting `defaultMode` and in saved
chats it means `ask` as well.

### The mode `auto`

In it, file changes and commands run without asking, unknown programs too. Commits, pushes,
publishing and deploying, throwing work away with git, deleting data in a database, changes outside
the project or on other machines and administrator rights still ask, as far as the text of a command
shows them. Deleting inside the project runs. It is no sandbox. It holds for one chat and is never
the mode a chat starts in, not even one that was in it before and is opened again.

```json
{ "id": "mode", "category": "mode", "type": "select", "name": "Permission mode",
  "currentValue": "ask",
  "options": [
    { "value": "ask", "name": "Ask", "description": "…" },
    { "value": "auto", "name": "Auto", "description": "…",
      "_meta": { "codevello/warning": "File changes and commands now run without asking, also programs nobody checked. …" } }] }
```

- `codevello/warning` is there for modes the user should confirm first: show the text and switch
  only after a yes. Codevello itself does not ask again.
- The mode is missing from the list where it is not allowed: by the setting `allowAutoMode`, by the
  organisation, or because the chat works in a folder that holds the home directory. The list can
  change while a chat is open, with `config_option_update`. If the chat was in the mode, it goes
  back to `ask` and a `current_mode_update` says so.

```json
{ "sessionId": "sess_1", "configId": "mode", "value": "auto" }
```
```json
{ "sessionId": "sess_1", "update": { "sessionUpdate": "notice", "severity": "warning",
  "title": "Auto mode is on", "description": "File changes and commands now run …" } }
```
```json
{ "code": -32602, "message": "Invalid params: The auto mode is turned off by the security configuration." }
```

### Approving a command

`session/request_permission` says in `_meta` why it asks, for the user to read:

```json
{ "sessionId": "sess_1",
  "toolCall": { "toolCallId": "call_1", "status": "pending",
    "title": "Run a shell command",
    "rawInput": { "command": "npm test -- --watch=false" },
    "_meta": { "codevello/reason": "…" } },
  "options": [
    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
    { "optionId": "allow-session", "name": "Allow this exact command for the session", "kind": "allow_always" },
    { "optionId": "allow-alike", "name": "Allow `npm test …` for the session", "kind": "allow_always" },
    { "optionId": "deny", "name": "Deny", "kind": "reject_once" }] }
```
```json
{ "outcome": { "outcome": "selected", "optionId": "allow-alike" } }
```

- Two options have the kind `allow_always`, so tell them apart by `optionId` and show their `name`.
- `allow-session` covers this command, word for word. `allow-alike` covers everyday commands with
  the same beginning, and never one that is risky or chained to others.
- `allow-alike` is only there for a single everyday command, and both only in
  `ask`: an approval in `read-only` or `auto` is for one time. For a writing MCP call
  `allow-session` is there in `auto` too, and for a file change in no mode. An `optionId` that was not offered counts as a refusal.
- Commands run at the root of the project. One that moves elsewhere before it does anything else,
  such as `cd web && npm test`, is asked for as "Run a shell command in web", with
  `"cwd": "web"` in `rawInput`: relative to the root, or the full path outside of it.
- In `auto`, `codevello/reason` names what was found: "The auto mode asks here: `git push` sends
  commits to another machine."

### Approving to read in another repository

Reading, listing and searching outside the project asks once for each repository, in every mode:

```json
{ "sessionId": "sess_1",
  "toolCall": { "toolCallId": "call_1", "status": "pending",
    "title": "Read in the repository sdk, which is at /home/me/work/sdk",
    "rawInput": { "name": "sdk", "folder": "/home/me/work/sdk", "isRepository": true } },
  "options": [
    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
    { "optionId": "allow-session", "name": "Allow reading there for this chat", "kind": "allow_always" },
    { "optionId": "allow-always", "name": "Always allow reading there, saved in your settings", "kind": "allow_always" },
    { "optionId": "deny", "name": "Deny", "kind": "reject_once" }] }
```

- `folder` is the root of the repository, or the folder of the file where there is none.
- The answer covers every file there except those with credentials. Changes are refused without a
  question.
- `allow-always` adds the folder to the setting `readableFolders` and holds in every open chat. If it
  cannot be saved, it holds for this chat and a `notice` says so.
- Folders named with [`_codevello/folders/set`](#_codevellofoldersset) need no question.

## File changes

A tool call that changed a file says so in `_meta` when it ends, and again when the chat is loaded:

```json
{ "sessionUpdate": "tool_call_update", "toolCallId": "call_1", "status": "completed",
  "_meta": { "codevello/durationMs": 12,
    "codevello/change": { "path": "src/app.ts", "additions": 4, "deletions": 1,
                          "id": "8f14e45fceea467a9b1c", "undone": false } } }
```

`path` is relative to the project. `id` is `null` where the texts were not kept: for changes above
2 MiB, the oldest beyond 16 MiB in one chat, and, once the chat was opened again, for texts that
hold what looks like a credential.

### `_codevello/changes/get`

What the file held before and after the change; `before` is `null` for a file it created.

```json
{ "sessionId": "sess_1", "id": "8f14e45fceea467a9b1c" }
```
```json
{ "path": "src/app.ts", "before": "let a = 1;\n", "after": "let a = 2;\n" }
```
```json
{ "code": -32602, "message": "What the file held before and after this change is not kept any more.",
  "data": { "reason": "not_kept" } }
```

`reason` is `blocked` for a file the agent may not read any more.

### `_codevello/changes/undo`

Takes changes back, by their `id`. Several of one file are taken back together. With
`"check": true` nothing happens yet: show the user the answer and ask, then send it without.

```json
{ "sessionId": "sess_1", "changes": ["8f14e45fceea467a9b1c", "c9f0f895fb98ab9159f5"], "check": true }
```
```json
{ "commands": true,
  "files": [
    { "path": "src/app.ts", "action": "restore", "reason": null },
    { "path": "src/new.ts", "action": "delete", "reason": null },
    { "path": "src/other.ts", "action": "keep", "reason": "It was changed since." }] }
```

- A file is only touched while it holds exactly what the agent left in it. `restore` gives it back
  what it held before, `delete` removes one the agent created, `keep` leaves it alone for the
  `reason` given. Without `check` the answer says what was done, which can differ from what the
  check said.
- The permission mode and the rules for files apply: in `read-only` every file is kept. The user's
  confirmation stands for the approval of the other modes.
- `commands` says that the same answer also ran commands or tools of MCP servers. What those did is
  never taken back; say so.
- The change is `undone` from then on, and the model is told with the next message.
- Errors: `busy` while an answer is written, `nothing_to_undo`.

### Unsaved files

An editor that sets `clientCapabilities.fs.readTextFile` is asked with `fs/read_text_file` for each
file the agent reads, is given as `@file` or is about to change, after the rules for files allowed
it. Answer with the text as it is in the editor. Outside the project, only files in the folders
named with [`_codevello/folders/set`](#_codevellofoldersset) are asked for. Searching and listing go by what is saved.

If the text is not the saved one, the agent reads the text in the editor, and does not change the
file: it asks first, in every mode, also in `auto`.

```json
{ "sessionId": "sess_1",
  "toolCall": { "toolCallId": "call_1", "status": "pending",
    "title": "Change src/app.ts, which is not saved",
    "_meta": { "codevello/reason": "…", "codevello/unsaved": { "path": "src/app.ts" } } },
  "options": [
    { "optionId": "continue", "name": "It is saved or discarded", "kind": "allow_once" },
    { "optionId": "deny", "name": "Leave the file alone", "kind": "reject_once" }] }
```

`continue` approves nothing: the agent looks again, asks once more if the file is still not saved,
and then asks for the change itself where the mode does. What is typed while that question is open
stops the change. `fs/write_text_file` is not used; changes are written to the disk.

## MCP servers

Servers connect in the background: `session/new` answers at once, and each server reports its own
state. The first message of a chat waits up to 8 seconds, counted from a server's start, for those
still starting.

### A server

```json
{ "name": "docs", "description": "Team handbook",
  "enabled": true, "canToggle": true,
  "readOnly": true,
  "source": "user", "editable": true, "lockedReason": null,
  "revision": "bf8c6af317afa2be",
  "transport": "http",
  "url": "https://mcp.example.com/mcp",
  "headers": [
    { "name": "Authorization", "value": null, "secret": true, "stored": true },
    { "name": "X-Team", "value": "web", "secret": false }],
  "allowInsecureHttp": false,
  "oauth": null, "signedIn": null,
  "state": "connected", "problem": null,
  "tools": [{ "name": "find", "description": "Finds pages", "access": "read", "tokens": 20 }],
  "toolTokens": 20,
  "missingSecrets": [], "warnings": [] }
```

- `transport` is `http` as above, or `stdio` with `command`, `args` and `env` (pairs like
  `headers`).
- `source` is `user`, `organization` or `editor` (passed along in `session/new`). Only the first
  can be edited; `lockedReason` says why. `canToggle` tells whether the switch works.
- `readOnly` is the user's statement that tools of this server may run without asking. A tool's
  `access` is what counts in the end: `write` asks.
- `state` is one of

| `state` | Meaning |
|---|---|
| `disabled` | Switched off |
| `idle` | Saved, but not in use in this chat: no `sessionId` was given, or the file was changed elsewhere. `reconnect` takes it over. |
| `starting` | Being connected |
| `connected` | Ready |
| `signInRequired` | `problem.action` is `signIn`, or `edit` where no OAuth client is set |
| `error` | See `problem` |

- `problem` explains the last two states. `detail` is the technical part, such as the end of what
  a local server wrote to its error output; show it folded away.

```json
{ "code": "programNotFound", "message": "The program was not found.",
  "detail": "cannot start 'npx': No such file or directory",
  "nextStep": "Install the program, or enter its full path, …", "action": "edit" }
```

  `code` is `signInRequired`, `programNotFound`, `notStarted`, `ended`, `missingSecret`,
  `insecureAddress`, `unreachable`, `timedOut`, `refused`, `wrongAddress` or `server`. `action` is
  the button to offer: `signIn`, `edit` or `reconnect`.
- `tokens` and `toolTokens` estimate what the tools take in every request.
- A pair with `"inPlainText": true` is a credential somebody wrote into the file. It is not shown.
  Saving the server moves it to the credential store.
- `missingSecrets` names credentials the configuration refers to and nobody has entered.
- `[REDACTED]` in `args` or `url` stands for a credential in the file. Sent back unchanged, it
  keeps its value.

### `_codevello/mcp/list`

```json
{ "sessionId": "sess_1" }
```
```json
{ "servers": [], "toolsAreSearched": false,
  "configFile": "/home/me/.config/codevello/config.toml" }
```

`toolsAreSearched`: the tools of all servers together are too many, so the model gets a search
over them instead of the full list, and `toolTokens` is not spent on every request.

```json
{ "code": -32603,
  "message": "There is a mistake in the configuration file /home/me/.config/codevello/config.toml, line 12.",
  "data": { "reason": "config_invalid", "line": 12, "path": "/home/me/.config/codevello/config.toml" } }
```

### `_codevello/mcp/save`

Adds a server, or changes `originalName`, which may also rename it.

```json
{ "sessionId": "sess_1",
  "originalName": "docs", "revision": "bf8c6af317afa2be",
  "server": {
    "name": "docs", "description": "", "enabled": true, "readOnly": false,
    "transport": "http", "url": "https://mcp.example.com/mcp",
    "headers": [{ "name": "Authorization", "value": "Bearer …", "secret": true },
                { "name": "X-Team", "value": "web" }],
    "allowInsecureHttp": false,
    "oauth": { "clientId": "codevello", "scopes": [], "authorizationUrl": null,
               "tokenUrl": null, "redirectPort": 0, "resource": null } } }
```
```json
{ "saved": true, "server": { "name": "docs", "state": "starting" }, "warnings": [] }
```

- A pair without `value` keeps the value it has. So a form sends a stored credential back as
  `{ "name": "Authorization" }`.
- `secret` puts the value into the credential store. Left out, it is recognised by the name
  (`…TOKEN`, `…KEY`, `Authorization`) or the format. A value in a format only credentials have is
  stored there in any case, and so are credentials in arguments and in the query of an address.
- `values` (name to value) fills references of the form `${secret:NAME}` used in the draft.
- `${workspace}` in `args` and `env` stands for the project directory.
- `revision` is the one the form was filled from. It makes a change from another window an error
  instead of losing it.
- `oauth.resource`: `""` leaves the parameter out, which some providers need.

**A local server starts a program**, so the user has to see it first. Unless the server already
starts exactly this, the answer saves nothing and asks:

```json
{ "saved": false,
  "confirm": {
    "launch": { "command": "npx", "args": ["-y", "some-server@1.2.0", "${workspace}"],
                "env": { "SOME_TOKEN": "${secret:SOME_TOKEN}" } },
    "program": "/usr/bin/npx" },
  "warnings": [] }
```

Show `launch` completely, then send the same request again with `"confirmed": <launch>` as it was
received. If anything in the draft changed in between, the question comes again. `program` is the
file behind the command, `null` if it was not found. A command without a path is searched for in
`PATH`, then where version managers (nvm, Volta, fnm, asdf, mise), Homebrew and the usual installers
put programs, and never in the project. The same file is started later.

```json
{ "code": -32602, "message": "The address changed. Enter the value of Authorization again to send it there.",
  "data": { "reason": "address_changed", "names": ["Authorization"] } }
```

### `_codevello/mcp/test`

The request of `save`. Connects, lists the tools, and keeps nothing. May answer with `confirm` like
`save`, with `ok` in place of `saved`. Takes up to two minutes for a server that is downloaded first.

```json
{ "ok": true, "state": "connected", "problem": null, "warnings": [],
  "tools": [{ "name": "find", "description": "Finds pages", "access": "read", "tokens": 20 }],
  "toolTokens": 20 }
```

A server that cannot be reached is `ok: false` with `state` and `problem` as above. A draft that
cannot be tried is an error:

```json
{ "code": -32602, "message": "Enter a command.", "data": { "reason": "missing_command" } }
```

### `_codevello/mcp/set_enabled`

```json
{ "sessionId": "sess_1", "name": "docs", "enabled": false }
```
```json
{ "server": { "name": "docs", "state": "disabled" } }
```
```json
{ "code": -32602, "message": "Your organisation switched this server off.",
  "data": { "reason": "organization", "name": "docs" } }
```

### `_codevello/mcp/delete`

Removes the server with its credentials and its sign-in. `warnings` says so if the credential
store could not be reached.

```json
{ "name": "docs" }
```
```json
{ "warnings": [] }
```
```json
{ "code": -32602, "message": "There is no MCP server `docs`.",
  "data": { "reason": "unknown_server", "name": "docs" } }
```

### `_codevello/mcp/reconnect`

Needs `sessionId`. Reads the server from the file again, so it also takes over what was changed by
hand. Answers at once, usually with `starting`; the errors are those of `delete`.

```json
{ "sessionId": "sess_1", "name": "docs" }
```
```json
{ "server": { "name": "docs", "state": "starting" } }
```

### `_codevello/mcp/login`, `_codevello/mcp/cancel_login`, `_codevello/mcp/logout`

The program listens for the browser's return; the editor opens the page.

```json
{ "name": "docs" }
```
```json
{ "authorizationUrl": "https://login.example.com/authorize?…",
  "callbackPort": 49152, "expiresInSeconds": 180 }
```
```json
{ "code": -32602, "message": "This server has no OAuth client ID to sign in with.",
  "data": { "reason": "no_oauth", "name": "docs" } }
```

The browser returns to `127.0.0.1:<callbackPort>` on the machine the program runs on. If the
editor is on another one, forward that port first. How it ends comes as a notification; signed in,
the server connects again in every chat. A second `login` for a server replaces the first.

`cancel_login` takes `{ "name": "docs" }` and answers `{ "cancelled": true }`, or `false` if none
was waiting. `logout` takes `{ "name": "docs" }`, removes the tokens stored here and answers
`{ "server": … }`. It does not revoke them at the provider.

### Notification `_codevello/mcp/changed`

```json
{ "sessionId": "sess_1", "name": "docs", "server": { "name": "docs", "state": "connected" } }
```

`server` is complete, or `null` once it was removed. The first ones may arrive before the answer to
`session/new`: call `mcp/list` once the session is open, then follow the notifications. What
arrives last is how a server is, whether a notification or an answer to `mcp/list`: take them up in
that order. A program up to 0.3 may send the answer after newer notifications. With one, ask again if a
notification arrived meanwhile.

### Notification `_codevello/mcp/login_finished`

```json
{ "name": "docs", "outcome": "failed", "message": "sign-in was cancelled or failed: timed out waiting for the browser" }
```

`outcome` is `signedIn`, `cancelled` or `failed`; only the last has a `message`.

## Import of MCP servers

Reads what other programs use: `{"mcpServers": {…}}`, the `{"servers": {…}, "inputs": […]}` of
VS Code, also inside `"mcp"`, and a bare object of servers. Comments and trailing commas are fine.

### `_codevello/mcp/preview_import`

```json
{ "text": "{ \"servers\": { \"gh\": { … } } }" }
```
```json
{ "servers": [{
    "name": "gh", "as": "gh", "status": "needsValues", "replaceable": false,
    "enabled": true, "description": "", "transport": "stdio",
    "confirm": { "launch": { "command": "npx", "args": ["-y", "gh-server"],
                             "env": { "GITHUB_TOKEN": "${secret:t}", "A_KEY": "${secret:A_KEY}" } },
                 "program": "/usr/bin/npx" },
    "toCredentialStore": ["A_KEY"],
    "missing": [{ "name": "t", "prompt": "GitHub token" }],
    "notes": ["Its approvals are not taken over: a tool that writes asks before it runs."],
    "warnings": [] },
  { "name": "old", "status": "unsupported", "notes": [],
    "problem": "It uses the SSE transport, which MCP has retired. …" }] }
```

- `status`: `ready`, `needsValues` (ask for `missing`), `exists` (needs another name, or `replace`
  where `replaceable`) or `unsupported` (see `problem`). An `exists` entry can have `missing` too.
- `toCredentialStore` names the credentials found in the text. They are not repeated.
- `http` servers have `url` and `headers` (name to text) instead of `confirm`.

```json
{ "code": -32602, "message": "This is not valid JSON; see line 3, column 7.",
  "data": { "reason": "invalid_json", "line": 3, "column": 7 } }
```

### `_codevello/mcp/save_import`

Sends the same text again with what the user chose. `name` is the one in the text; everything else
is optional except `confirmed` for a local server.

```json
{ "sessionId": "sess_1", "text": "…",
  "servers": [{ "name": "gh", "as": "github", "replace": false, "enabled": true,
                "values": { "t": "ghp_…" },
                "confirmed": { "command": "npx", "args": ["-y", "gh-server"],
                               "env": { "GITHUB_TOKEN": "${secret:t}", "A_KEY": "${secret:A_KEY}" } } }] }
```

Each server is saved on its own. A result is the answer of `mcp/save` with `name`, or has `error`:

```json
{ "results": [
  { "name": "gh", "saved": true, "server": { "name": "github", "state": "starting" }, "warnings": [] },
  { "name": "docs", "saved": false,
    "error": { "reason": "name_taken", "message": "There is an MCP server `docs` already." } }] }
```

A `missing` value that is not given does not prevent saving: the server then has the problem
`missingSecret`.

## Settings

### `_codevello/settings/get`

```json
{ "sessionId": "sess_1" }
```
```json
{ "settings": [
    { "key": "language", "value": "auto", "source": "default", "default": "auto",
      "editable": true, "lockedReason": null, "applies": "nextMessage" },
    { "key": "knowledgeFolder", "value": "~/handbook", "source": "user", "default": null,
      "editable": true, "lockedReason": null, "applies": "nextMessage",
      "folder": { "path": "/home/me/handbook", "exists": true, "documents": 12, "more": false } },
    { "key": "allowShellCommands", "value": false, "source": "organization", "default": false,
      "editable": false, "lockedReason": "Set by your organisation.", "applies": "now" }],
  "files": [
    { "id": "instructions", "path": "/home/me/.config/codevello/instructions.md",
      "exists": false, "canPrepare": true }] }
```

| `key` | Value | `applies` |
|---|---|---|
| `language` | text up to 40 characters; `auto` follows the user | `nextMessage` |
| `responseStyle` | text up to 500 characters | `nextMessage` |
| `knowledgeFolder` | path or `null`; `~` and variables are expanded, a relative one is looked for in each project | `nextMessage` |
| `defaultMode` | an `id` of `options`; the mode a new chat starts in, never `auto` | `newChat` |
| `allowShellCommands` | whether commands may be proposed at all | `now` |
| `allowAutoMode` | whether a chat may be switched to the [mode `auto`](#the-mode-auto) | `now` |
| `requireDiffConfirmation` | whether every file change is shown and confirmed in the mode `auto` too; off by default | `now` |
| `auditMcpCalls` | whether MCP calls are logged | `now` |
| `discoverModels` | whether the connection in use is asked for its models without being told to | `now` |
| `allowGitlabReads` | whether the agent may read the GitLab project of a repository, where the user signed in | `now` |
| `allowOtherRepositories` | whether the agent may read files outside the project | `now` |
| `readableFolders` | a list of absolute paths, `~` allowed: folders outside the project that are read without a question. A folder that is added has to exist and may be no disk and no home directory; one that is left out is closed again | `now` |

- `source`: `default`, `organization`, `user` or, for the knowledge folder, `project`.
- `default`: what a reset leads to.
- `folder`: `null` when none is set. `exists: false` when it is missing. `perProject: true` with
  `exists: null` for a relative path without a `sessionId`. `more`: there are more documents than
  counted.
- `files`: `instructions` (the user's own), `configuration` and, with a session, `projectRules`
  (`AGENTS.md`) and `personalNotes`. All are read again before the next message when they changed.

### `_codevello/settings/set`

One setting at a time. `null` goes back to the default. `"check": true` saves nothing and answers
`{ "folder": … }` for the knowledge folder and `{ "value": … }` for the others.

```json
{ "sessionId": "sess_1", "key": "language", "value": "Finnish" }
```
```json
{ "setting": { "key": "language", "value": "Finnish", "source": "user" }, "applies": "nextMessage" }
```
```json
{ "code": -32602, "message": "Set by your organisation.",
  "data": { "reason": "organization", "key": "allowShellCommands" } }
```

```json
{ "code": -32602, "message": "The auto mode is switched on in a chat, for that chat only.",
  "data": { "reason": "invalid_value", "key": "defaultMode" } }
```

An organisation locks `allowAutoMode` by setting it to `false`, and `requireDiffConfirmation` by
setting it to `true`. The second leaves the mode `auto` available.

`applies` is when open chats follow: `now`, `nextMessage`, or `newChat`, where the user should be
told that this chat stays as it is.

### `_codevello/settings/prepare_file`

Creates the file if it is not there, so that the editor can open it. `id` is `instructions` or
`configuration`. New instructions hold the built-in text, since such a file replaces it.

```json
{ "id": "instructions" }
```
```json
{ "path": "/home/me/.config/codevello/instructions.md", "created": true }
```
```json
{ "code": -32603, "message": "/home/me/.config/codevello/instructions.md cannot be created: …",
  "data": { "reason": "file" } }
```

## Context

### `_codevello/context/get`

What the next request carries besides the new message. Works while a turn runs, then as of the last
step. `sessionId` is required.

```json
{ "sessionId": "sess_1" }
```
```json
{ "connection": "team", "model": "gpt-4.1",
  "contextWindow": 128000, "contextWindowSource": "server", "maxOutputTokens": 8192,
  "reportedTokens": 4210, "estimatedTokens": 3987,
  "parts": [
    { "kind": "projectRules", "group": "fixed", "label": "Project rules (AGENTS.md)",
      "path": "/work/AGENTS.md", "count": 1, "tokens": 410 },
    { "kind": "mcpTools", "group": "fixed", "label": "docs", "path": null, "count": 2, "tokens": 37 },
    { "kind": "toolResults", "group": "conversation", "label": "Tool results", "path": null,
      "count": 6, "tokens": 1890 }] }
```
```json
{ "code": -32002, "message": "Resource not found: no such session", "data": { "sessionId": "sess_1" } }
```

- `reportedTokens` is what the provider counted for the last request and answer; `null` before the
  first one, after the conversation got shorter and where the provider does not count. `contextWindow` is `null` when
  nobody knows it. `tokens` are estimates (four characters each), so show the parts
  as shares, not as exact numbers.
- Older long tool results are shortened once that saves enough. Pages of files that were read again
  later go with them. `parts` and `estimatedTokens` count
  them the way the next request carries them. If the conversation has to be summarised first, that
  request is smaller still.
- `fixed` parts go out with every request, `conversation` grows. `kind` is `systemPrompt`,
  `defaultInstructions`, `organizationInstructions`, `userInstructions`, `preferences`,
  `teamInstructions`, `environment`, `knowledgeIndex`, `projectRules`, `personalNotes`,
  `repository`,
  `mcpServers` (the list of servers), `builtinTools`, `mcpTools` (one per server, or one for the
  search), `userMessages`, `attachedFiles`, `images`, `answers` or `toolResults`.

## Compacting

Uses the protocol's own commands. After every session is opened, the editor gets

```json
{ "sessionId": "sess_1", "update": { "sessionUpdate": "available_commands_update",
  "availableCommands": [{ "name": "compact",
    "description": "Summarise the older part of the conversation to free room in the context window" }] } }
```

and runs it with a prompt of just that:

```json
{ "sessionId": "sess_1", "prompt": [{ "type": "text", "text": "/compact" }] }
```
```json
{ "stopReason": "end_turn" }
```

Before the answer come a `compaction_update` (a `notice` for an editor without that capability)
with what was done in `_meta["codevello/detail"]`, and a `usage_update` with an estimate. If the
conversation is too short, there is a notice "Nothing to compact". It can be cancelled like any
turn and then changes nothing. While another turn runs, it is refused like any prompt:

```json
{ "code": -32600, "message": "Invalid request: this session is still answering a prompt" }
```

## Files

### `_codevello/folders/set`

The folders open in the editor, as absolute paths. Every chat may read in them without a question,
those opened later too, and change files only in its own project. Send it after `initialize`, and
again with the whole list when it changes; one that is no longer in it is closed. Name only what the
user opened. A disk or a home directory is left out.

```json
{ "folders": ["/home/me/work/shop", "/home/me/work/sdk"] }
```
```json
{}
```

### `_codevello/files/search`

Files to mention with `@`, best match first, without those the agent may not read. `sessionId` is
required. `limit` defaults to 30, at most 200.

```json
{ "sessionId": "sess_1", "query": "guide", "limit": 30 }
```
```json
{ "files": [{ "path": "guide.md" }, { "path": "@docs/style-guide.md" }] }
```
```json
{ "code": -32002, "message": "Resource not found: no such session", "data": { "sessionId": "sess_1" } }
```
