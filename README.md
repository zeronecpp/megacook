# megacook

[English](#english) | [中文](#中文)

---

<a id="english"></a>

## English

**MegaCook** is a lightweight desktop Agent Development Environment (Tauri + React + Rust) that turns local, SSH, and cloud coding Agent CLIs into collaborative teammates on a unified issue board and project workbench.

### Features

- **Issue Board & Workflow Automation**: Kanban/list views, status handoffs, `@mention` comment routing, `/fresh` session resets, and optional Worker/Supervisor review loops.
- **Multi-Agent Runtimes**: Supports Cursor Agent, Codex (App-Server / CLI / Cloud), Antigravity (`agy`), Claude Code, Gemini CLI, CodeBuddy, OpenCode, and custom CLIs — locally or over detached SSH sessions.
- **Live Guardrails & Steering**: Protocol-level approval rules (workspace boundaries, protected paths, read-only review mode) and mid-turn steering with image attachments.
- **Config-Driven Workbench**: Project-agnostic by default. Auto-discovers `.megacook.json` in your project root for custom branding, labels, CLI/registry overrides, guardrails, Unreal Engine integration, and custom tasks.

### Quick Start

```bash
npm install
npm run tauri dev
```

Build desktop release:

```bash
npm run tauri build
```

### Project Configuration

Place a `.megacook.json` file in your project root (see [`megacook.example.json`](./megacook.example.json)), or select any JSON config file in **Settings**.

---

<a id="中文"></a>

## 中文

**MegaCook** 是一款基于 Tauri + React + Rust 的轻量级桌面端 Agent 开发环境（ADE），可将本机、SSH 远程或云端编程 Agent CLI 接入统一的任务看板与工程工作台。

### 核心特性

- **Agent 任务看板与工作流**：支持看板/列表视图、列状态自动交接（Handoff）、评论 `@mention` 路由、`/fresh` 重开会话，以及可选的 Worker / Supervisor 自动审阅闭环。
- **多运行时支持**：原生适配 Cursor Agent、Codex（App-Server / CLI / Cloud）、Antigravity（`agy`）、Claude Code、Gemini CLI、CodeBuddy、OpenCode 及自定义 CLI，支持本机运行与断线续传的 SSH 远程运行。
- **实时护栏与中途插话**：协议级权限审批（工作区边界、受保护路径、只读审阅模式），支持任务运行过程中途插话及图片附件。
- **全配置化工程工作台**：默认无任何特定项目硬编码。自动加载项目根目录下的 `.megacook.json`，支持自定义应用标题、标签、CLI/镜像源覆盖、护栏规则、Unreal Engine 集成与自定义任务。

### 快速开始

```bash
npm install
npm run tauri dev
```

构建桌面安装包：

```bash
npm run tauri build
```

### 项目配置

在目标项目根目录放置 `.megacook.json`（参考 [`megacook.example.json`](./megacook.example.json)），或在应用右上角 **设置** 中手动指定配置文件路径即可生效。
