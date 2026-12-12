# Custom plugins in VectoCode

Open **Extensions → Plugins**, or enter `/plugins`. A plugin bundles reusable prompt commands and instructions. Each entry prepares editable text in the current chat. Review the draft and choose **Send** to start work. Configuration, enabling, previewing and exporting do not install software or grant a model access to a tool.

## Choose the audience

**Workspace** is selected for every new plugin and import. The scope is visible when reviewing and saving. An existing installation keeps its scope when edited.

| Decision | Workspace | This project |
| --- | --- | --- |
| Where it works | Every current and future project, plus chats with No project, in this local VectoCode workspace | Only chats belonging to the selected project |
| Where it is kept | The local VectoCode database for this workspace | The same database, keyed to the project. No repository file is created |
| Example | Make `/release:check` available wherever you work | Keep `/client:brief` specific to one repository |
| Disable | Disable for workspace stops future use everywhere. Existing project exclusions remain | Disable affects that installation only. For an inherited plugin, Disable here opts this project out |
| Enable | Confirm the wider audience. Projects that opted out stay excluded | Enable a local installation, or Restore inheritance for a workspace entry. A disabled workspace plugin stays disabled |
| Edit | Save disables the replacement for the workspace until reviewed and enabled again | Save disables the replacement only in this project |
| Remove | The definition and its project exclusions are removed | Only the local definition is removed |

Selecting **This project** in the list shows local plugins first and inherited plugins separately. No project has no project-only scope. A project’s opt-out survives switching, restarting and editing the workspace definition. To change an inherited definition, return to Workspace. Prior chats and exported copies remain unchanged.

A workspace is the data directory used by this VectoCode installation. Another device, another data directory and a Git checkout do not inherit these plugins. Moving a definition between scopes requires a deliberate export and import. Use a new ID if you want to keep the old copy. Two projects can independently use the same ID. A workspace ID cannot shadow a project installation or vice versa.

## Create, inspect and use a plugin

1. Choose **Create plugin** and fill in a name, ID, command name, description and instructions. Use **Edit JSON** for multiple commands or skills. Alternatively use **Import JSON** to review an existing local file.
2. Confirm the scope, inspect all prompts and choose **Save disabled**. Open the saved row. Choose **Enable for workspace** and confirm, or **Enable** for a project installation.
3. Type `/release:check authentication changes` in the composer, or choose **Use in chat** on an enabled entry. The first action prepares a draft. Existing message text is preserved when inserting from Plugins. Review the result before sending.
4. To update the bundle, choose **Edit JSON**, inspect the replacement and save it. Enable the reviewed version explicitly. If another window already changed it, refresh the list and recheck the current version before retrying.
5. **Export JSON** saves the definition without activation, exclusions or permission grants. Treat the prompt text as private. Remove confidential instructions before sharing.

## Example manifest

```json
{
  "format": 1,
  "id": "release",
  "name": "Release review",
  "description": "Reusable checks for a release.",
  "commands": [
    {
      "name": "check",
      "description": "Check changes",
      "prompt": "Review $ARGUMENTS for regressions. Report concrete evidence and open questions."
    }
  ],
  "skills": [
    {
      "name": "notes",
      "description": "Draft a release note",
      "prompt": "Write a short release note for the selected changes. Describe any manual upgrade steps."
    }
  ]
}
```

Both commands and skills are available as `/plugin-id:entry-name`. Arguments replace `$ARGUMENTS` or are appended when no placeholder is present. Keep plugin IDs and entry names to 1–36 lowercase letters, digits or hyphens, beginning with a letter. A definition contains 1–32 entries in total. Entry names must be unique across both lists. The JSON limit is 64 KiB. A prompt can use up to 16 KiB. The expanded draft can use up to 64 KiB.

Built-ins, aliases and existing project or global Markdown commands take precedence. Choose another ID or name on collision. Known vault secrets, executable fields, install scripts, hooks, direct slash or shell commands and unknown manifest properties are rejected. The validator cannot detect every private detail in ordinary prose. Review the complete text and avoid including credentials. Access to MCP servers and inherited CLI connections is managed separately under **Extensions → Model access**.

## Test boundaries

The core tests in `crates/vectocode-core/src/plugins.rs` exercise validation, persistence and expansion. The service tests in `crates/vectocode-server/tests/api_integration.rs` cover installation, revision conflicts, workspace inheritance, local exclusions and removal. To run the isolated end-to-end walkthrough after building the UI and server, use `python tests/plugin-workflow.py` with Playwright and Chromium installed. Set `VECTOCODE_SERVER_BIN` and `VECTOCODE_UI_DIR` when using non-default build locations.
