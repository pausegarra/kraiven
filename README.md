# Kraiven

A native macOS workspace for working with Codex across local projects and ChatGPT accounts. The desktop interface uses Rust and GPUI.

## Development on macOS

Install Rust 1.95 or later, the Xcode Command Line Tools, Git, and the Codex CLI. The app builds its Metal shaders at runtime.

```sh
cargo run --locked
cargo test --workspace --locked
```

Set `KRAIVEN_DATA_DIR` to an absolute directory to develop against a separate workspace.

## macOS installer

```sh
./scripts/bundle-macos.sh
```

The script generates `target/release/bundle/macos/Kraiven.app` and verifies the new installer under `target/release/bundle/dmg/`. `npm run bundle` runs the same script. The previous `npm run tauri build -- --bundles app,dmg` command remains as an npm alias that runs this script and copies the verified DMG to the previous output path.

Quit the previous copy of Kraiven before replacing it from the DMG. Run one installed copy per workspace. The older app cannot coordinate concurrent writes with GPUI. The GPUI app reuses the workspace and account directories under `~/Library/Application Support/dev.kraiven.desktop` and imports the prior window state and user preferences on its first launch.

## Usage

1. Add a project directory from **Projects**.
2. In **Accounts**, name a profile and complete the ChatGPT sign-in in your browser. Create one profile per ChatGPT account or workspace.
3. Right-click a project and open **Project settings** to save its default account, model, and reasoning effort for new chats. Use the model picker in a chat to change the settings for your next message.
4. Open a file from **Files** and press `⌘S` to save it in the editor. The editor supports UTF-8 text files up to 2 MiB.
5. Review staged and unstaged changes and new files in **Changes**. **Accounts** shows the usage limits and reset times reported by Codex.
6. Open **Usage** in the top bar to see token counts for local Kraiven sessions. Filter by account, project, or UTC date range, or select a bar to see a breakdown for those days. Usage can be grouped by agent, project, account, model, or date.

Use the folder button in **Projects** to create a collapsible project group. Move existing projects into it from **Project settings → Project folder**. Projects can inherit the folder's default account, model, and reasoning effort or override each setting independently.

The collapsible **Standalone chats** section lists chats without a project. They share the `standalone/` folder inside Kraiven's local data directory. Use the section's context menu to view archived chats or reveal the folder in Finder.

Chats show live updates from Codex. Expand the activity log to read commands and results, or open a file under **Changed files** to inspect its diff before the final response. The sidebar marks chats that are running, have an unread result, or need a reply or approval. macOS notifications announce completed turns and requests that need your attention.

Attach PNG, JPEG, GIF, or WebP images using the paperclip button, by pasting them, or by dragging them into the message box. Click an image in a chat to enlarge it. The ring next to **Send message** shows the latest context usage reported by Codex.

Press `Esc` or click the **×** in the top-right corner to close a secondary screen and return to the previous view. On macOS, `⌘W` closes the active editor or chat tab. To resize either sidebar, drag its divider or focus the divider and use the arrow keys.

Right-click a project, chat, file, or folder for more options. With the keyboard, focus a row and press `Shift+F10`. Active chats are shown in pages of 12. In **Project settings → Archived chats**, you can search, open, and restore archived chats.

The **Permissions** picker saves a global preference for future turns in all chats, including after restarting Kraiven. **Ask for approval** sends approval requests to you. **Approve for me** sends them to Codex's automatic reviewer. **Full access** expands access to files and system commands and requires confirmation when enabled.

Each profile has its own local Codex folder. Kraiven links each conversation to its project and profile. Before saving an open file, the editor checks whether the version on disk has changed.
