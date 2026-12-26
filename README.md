<div align="center">

<img src="ui/logo.svg" alt="" width="80">

# HUD

**See every coding agent on your computer in one place, and answer them with a click.**

[![Release](https://img.shields.io/github/v/release/Noofr/HUD)](https://github.com/Noofr/HUD/releases/latest)
[![CI](https://github.com/Noofr/HUD/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/Noofr/HUD/actions/workflows/ci.yml)
[![License](https://img.shields.io/github/license/Noofr/HUD)](LICENSE)

[Install](#install) · [Agents](#agents) · [Documentation](#documentation) · [Contributing](CONTRIBUTING.md) · [Releases](https://github.com/Noofr/HUD/releases)

</div>

![The dashboard: a permission request above three running sessions, a timeline, a map of the projects, usage, music and a list of projects](docs/img/dashboard.png)

HUD is a small widget on your desktop and a full dashboard for Claude Code, Codex, Antigravity, Qwen Code and OpenCode, whichever model they use. It runs on Windows, macOS and Linux.

- **Sessions**: what each agent is working on, with its helpers.
- **Requests**: read the diff or the command, then allow or deny it. Nothing is ever approved without your click.
- **Usage**: how much of your 5-hour and weekly limits is gone.
- **Projects**: stages, milestones, and a 3D map of the files being edited.
- **Several computers**: see and answer the sessions of one computer on another.
- **Your layout**: drag the tiles around, install add-ons from a GitHub link, or write your own in HTML.

<details>
<summary>More pictures</summary>
<br>
<p>
  <img src="docs/img/widget.png" width="29.4%" alt="The widget: a request to edit a file, with the buttons Deny and Allow, above the running session and the usage">
  <img src="docs/img/setup.png" width="69.3%" alt="The setup window at the step Agents, with a switch for each agent">
</p>

![The Brain: eight projects drawn as branching trees, with the names of the files that were just edited](docs/img/brain.png)

</details>

## Install

**macOS and Linux**

```sh
curl -fsSL https://github.com/Noofr/HUD/releases/latest/download/install.sh | sh
```

**Windows**, in PowerShell

```powershell
irm https://github.com/Noofr/HUD/releases/latest/download/install.ps1 | iex
```

A setup window then opens and takes you through the rest. You can skip every step, and nothing changes before you click. HUD keeps itself up to date.

| System | Needs |
|---|---|
| macOS | Apple silicon, macOS 14 or newer |
| Windows | Windows 10 or 11, `x86_64` |
| Linux | `x86_64` with WebKitGTK 4.1, for example Ubuntu 22.04 or Debian 12; [some things are missing](docs/install.md#what-it-runs-on) |

[Install without a script](docs/install.md#install) · [Remove it](docs/install.md#remove-it) · [Build from source](CONTRIBUTING.md#building)

## Agents

| | Sessions | Answer requests in HUD | Plan usage |
|---|:---:|:---:|:---:|
| Claude Code | ✓ | ✓ | ✓ |
| Codex | ✓ | ✓ | ✓ |
| Antigravity | ✓ | | ✓ |
| Qwen Code | ✓ | ✓ | |
| OpenCode | ✓ | ✓ | |

Another agent with hooks like Claude Code's needs only [a short file](docs/agents.md#describe-another-agent).

## Privacy

HUD runs on your computer and collects nothing. By itself it only asks GitHub for new versions, and you can switch that off. Everything else that can leave your computer, such as plan limits, music covers, add-ons and paired computers, starts with your choice: [the full list](docs/privacy.md).

## Documentation

- [Install, start and remove](docs/install.md)
- [Agents and their hooks](docs/agents.md)
- [Settings](docs/config.md)
- [Tiles and add-ons](docs/modules.md)
- [Several computers](docs/sync.md)
- [Troubleshooting](docs/troubleshooting.md)

## Contributing

Bug reports, ideas and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) explains how to build and test HUD, and the [code of conduct](CODE_OF_CONDUCT.md) applies everywhere in the project. Please report security problems [privately](SECURITY.md).

## License

[MIT](LICENSE). The libraries inside have [licences of their own](ui/vendor/LICENSES.txt); every download also lists those of its Rust parts, in `LICENSES-RUST.txt`.

HUD is an independent project. It is not made or endorsed by Anthropic, OpenAI, Google, Alibaba or the makers of OpenCode. Their names belong to them.
