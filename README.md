# Spindle

Spindle is a local-first workspace for AI chats and projects. Run models through Ollama or connect a hosted provider. Keep the discussion, plan, and generated files together in the same workspace.

- **Chat and Cowork.** Talk to a model, or give it a task that uses project files and tools. Review permission requests in the chat.
- **Model choice.** Pick a model for each conversation, compare responses from several models, and set fallbacks for long-running work.
- **Projects and sync.** Organize related chats and files, schedule work, and resume a project on a paired device.
- **Bobbins.** Give named workers their own models and instructions, run assignments, and review results in dedicated chats.
- **Computer use.** Preview generated files, test pages in an isolated browser, or connect your regular Edge or Chrome profile through Browser Link.

## Get started

1. Download the build for your system from [GitHub Releases](../../releases). Windows builds are available for x64. Linux builds are available for x64 and ARM64. The Android APK supports ARM64 devices running Android 8 or later.
2. Start Spindle from the folder you want to use as your workspace. On Linux, make the downloaded binary executable first. On Android, open the APK on your phone and allow installation when prompted.
3. For local models, start [Ollama](https://ollama.com/) and pull a model. Spindle connects to Ollama on `localhost:11434` without an API key. To use a different model server, open **Settings → Model providers**. On Android, use the server's network address.

## Documentation

| Topic | Guide |
| --- | --- |
| Features, controls and platform support, with links to their implementation | [Spindle feature inventory](docs/feature-inventory.md) |
| Models, chats, files, and automations | [Using Spindle](docs/user-guide.md) |
| Reviewing files and paired image metadata without leaving the folder | [Review files](docs/review-files.md) |
| Continuing, retrying, and branching illustrated stories in ComfyUI | [Story scenes](docs/story-scenes.md) |
| Limiting tasks to project files and checking generated media | [File-only tasks and media checks](docs/file-only-and-media.md) |
| Context windows, reply limits, and quantization | [How Spindle sizes a reply](docs/token-capacity.md) |
| Watch mode, staged edits, and isolated build checks | [Supervised development](docs/supervised-development.md) |
| Project folders, device pairing, and encrypted sync | [Projects and sync](docs/projects-and-sync.md) |
| Follow Codex, Claude Code, OpenCode and Hermes histories, branch from the latest copy or opt into experimental connected send | [Connected chats](docs/connected-chats.md) |
| Account limits, token charts, costs and optional usage sharing | [Usage reporting](docs/usage-reporting.md) |
| Named workers, assignments, and run history | [Bobbins](docs/bobbins.md) |
| Browser Link, permissions, and sandboxed builds | [Computer use](docs/computer-use.md) |
| Building, updating, and installing on Android | [Build and install](docs/build-and-install.md) |
| Terminal commands and agent integrations | [CLI and MCP](docs/cli-and-mcp.md) |
| Architecture and roadmap | [Project design](Spindle-Design.md) |
| Proposed workflow improvements and how to evaluate them | [Community workflow trials](docs/community-workflow-trials.md) |
| Upstream projects, bundled assets, and licenses | [Credits and licenses](docs/credits.md) · [Third-party notices](THIRD-PARTY-NOTICES.md) |
