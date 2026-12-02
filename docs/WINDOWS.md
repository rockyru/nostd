# Building and testing nostd on Windows

> **Status: experimental and untested.** macOS (Apple Silicon) is the primary target. The Rust backend has Windows code paths ([src-tauri/src/platform.rs](../src-tauri/src/platform.rs)), but nobody has built or run nostd on Windows yet. Expect rough edges, and please report what you hit (see [Reporting problems](#reporting-problems)).

These steps are for Windows 10 (21H2 or later) and Windows 11 on x64.

---

## 1. Install prerequisites (one time)

Install these in order. Use **PowerShell** for the commands; `winget` is built into Windows 10/11.

### 1.1 Microsoft C++ Build Tools

Rust on Windows links with the Microsoft C++ toolchain.

```powershell
winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"
```

Or download **Build Tools for Visual Studio 2022** from <https://visualstudio.microsoft.com/visual-cpp-build-tools/>, open the installer and tick **Desktop development with C++** (keep the default Windows 10/11 SDK selected).

### 1.2 WebView2

Windows 11 and up-to-date Windows 10 already have it. If unsure:

```powershell
winget install Microsoft.EdgeWebView2Runtime
```

### 1.3 Rust

```powershell
winget install Rustlang.Rustup
```

Close and reopen PowerShell, then:

```powershell
rustup default stable-x86_64-pc-windows-msvc
rustup component add rustfmt clippy
rustc --version
```

The toolchain **must** end in `-msvc`, not `-gnu`.

Without `winget`, download and run `rustup-init.exe` from <https://rustup.rs>. At its prompt, choose **1) Proceed with standard installation**. The default host is `x86_64-pc-windows-msvc`.

Check that everything works in a **new** PowerShell window:

```powershell
rustup show             # "Default host" and the active toolchain should end in -msvc
cargo --version
rustc --version
where.exe cargo         # should print only %USERPROFILE%\.cargo\bin\cargo.exe
```

rustup puts `cargo`, `rustc` and `rustup` in `%USERPROFILE%\.cargo\bin` and adds that folder to your user `Path`. Toolchains go in `%USERPROFILE%\.rustup`.

#### Already have Rust

- **Installed with rustup:** update to the latest stable with `rustup update stable`, then run the `rustup default` and `rustup component add` commands above.
- **Installed some other way** (Chocolatey, Scoop, MSYS2, or a standalone `.msi`): these often install the `-gnu` toolchain or leave out `rustup`. Uninstall it and install rustup as above. If `where.exe cargo` prints more than one path, the first one is what runs.
- **Rust is only in WSL:** WSL's `cargo` can't be used from Windows PowerShell, and building inside WSL makes a Linux app, not a Windows one. Install Rust on Windows as above.

To check that the Rust side builds on its own (without the frontend), run from the repo root:

```powershell
cargo check --manifest-path src-tauri\Cargo.toml
```

### 1.4 Node.js 22+ and pnpm

```powershell
winget install OpenJS.NodeJS.LTS
```

Reopen PowerShell, then:

```powershell
node --version          # must be v22 or newer
corepack enable
corepack prepare pnpm@11.17.0 --activate
pnpm --version
```

If `corepack enable` fails with a permissions error, run `npm install -g pnpm@11` instead.

#### Already have Node.js and npm, but not pnpm

Install pnpm with npm:

```powershell
npm install -g pnpm@11.17.0
```

Reopen PowerShell, then check `pnpm --version` prints `11.17.0`. If it says `pnpm` is not recognized, npm's global folder isn't on your `PATH`. Run `npm config get prefix` and add that folder (normally `%APPDATA%\npm`) to your user `Path`.

Don't use `npm install` or `npx pnpm` in place of a real pnpm install:

- `npm install` ignores `pnpm-lock.yaml`, so you get different dependency versions.
- `pnpm tauri dev` starts the frontend with `pnpm dev`, so `pnpm` itself has to be on your `PATH`.

### 1.5 Git for Windows

```powershell
winget install Git.Git
```

nostd looks for Git at `C:\Program Files\Git\cmd\git.exe` (or `%LOCALAPPDATA%\Programs\Git\cmd\git.exe`). The default installer location works.

### 1.6 Optional tools

nostd detects these automatically if installed:

| Tool | Install | Used for |
|---|---|---|
| GitHub CLI | `winget install GitHub.cli` | PR features |
| ripgrep | `winget install BurntSushi.ripgrep.MSVC` | Fast project search |
| OpenSSH client | Built in (`C:\Windows\System32\OpenSSH`) | Remote/SSH features |
| Ollama | `winget install Ollama.Ollama` | Local models |

### 1.7 Agent CLIs (for the Agents panel)

Install whichever you'll test and **sign in to each in a normal terminal first**; nostd uses your existing CLI login.

- **Claude Code:** the native installer is preferred (installs `claude.exe` to `%USERPROFILE%\.local\bin`):
  ```powershell
  irm https://claude.ai/install.ps1 | iex
  claude      # sign in once, then exit
  ```
- **Codex:** `npm install -g @openai/codex`, then run `codex` once to sign in.
- **Antigravity (`agy`):** install per its own docs.

nostd does **not** use your `PATH` to find agent CLIs. It checks only these folders (for `name.exe`, then `name.cmd`, then `name`):

1. `%USERPROFILE%\.local\bin`
2. `%LOCALAPPDATA%\Programs\<name>`
3. `%LOCALAPPDATA%\Microsoft\WinGet\Links`
4. `%APPDATA%\npm` (global npm installs)
5. `%ProgramFiles%\<name>`

---

## 2. Get the code and run it

In a **new** PowerShell window, check that every prerequisite is on your `PATH`. Each command should print a version. If one doesn't, see [Troubleshooting](#5-troubleshooting).

```powershell
cargo --version; node --version; pnpm --version; git --version
```

Then:

```powershell
git clone https://github.com/rockyru/nostd.git
cd nostd
pnpm install --frozen-lockfile
pnpm tauri dev
```

The first `pnpm tauri dev` compiles every Rust dependency and can take **10–20 minutes**. Later runs take seconds. A nostd window opens when it's done; edits to the Vue frontend hot-reload.

Clone to a short path such as `C:\dev\nostd` (see [Path too long](#path-too-long-or-cannot-find-file-during-the-rust-build)).

---

## 3. Build a standalone app (optional)

```powershell
# Windows installer (.exe) — output: src-tauri\target\release\bundle\nsis\
pnpm tauri build --bundles nsis

# Or just the program, no installer — output: src-tauri\target\release\nostd.exe
pnpm tauri build --no-bundle
```

Always pass `--bundles nsis` or `--no-bundle`. The config's default bundle target is `app`, which is macOS-only.

The build is **not code-signed**. When you run it, SmartScreen will show "Windows protected your PC": click **More info → Run anyway**.

---

## 4. What to test

Please try these and note what works and what doesn't:

1. **Open a folder** that is a Git repo, and one that isn't.
2. **Editor:** open, edit and save files; Markdown preview with a Mermaid diagram; open an image, a PDF and an SVG; open an `.html` file and click "Open in browser".
3. **Terminal:** open one (it normally starts `cmd.exe`, your `COMSPEC` shell), run commands, resize the panel.
4. **Git:** status, diff, stage and commit.
5. **Agents:** start a Claude or Codex session, send a prompt, try "Ask for approval" mode, and try the worktree-isolation toggle on a Git repo. Click files mentioned in the agent's replies.
6. **Workspaces:** create a workspace with two folders and run an agent in each.
7. Close the app while an agent or terminal is running, and check in Task Manager that no `claude`, `codex`, `node` or shell processes are left behind.

---

## 5. Troubleshooting

### `link.exe not found` / `linker 'link.exe' not found`

The C++ Build Tools are missing or incomplete. Install them as in [1.1](#11-microsoft-c-build-tools) with **Desktop development with C++**, then open a **new** terminal.

### `error: failed to run custom build command for 'libsqlite3-sys'` (or `ring`, `cc`, "cannot open include file 'stdlib.h'")

Same cause: the C compiler or Windows SDK is missing. Open the Visual Studio Installer → Modify Build Tools → make sure **MSVC v143 build tools** and a **Windows 11 (or 10) SDK** are ticked. Then run:

```powershell
cargo clean --manifest-path src-tauri\Cargo.toml
pnpm tauri dev
```

### Toolchain is `-gnu` instead of `-msvc`

`rustup show` lists `x86_64-pc-windows-gnu`. Fix:

```powershell
rustup default stable-x86_64-pc-windows-msvc
```

### `failed to run 'cargo metadata' ... program not found` / `'cargo' is not recognized` / `'pnpm' is not recognized`

`pnpm tauri dev` and `pnpm tauri build` call `cargo`, and it isn't on your `PATH`. Either Rust isn't installed, or it was installed after your terminal opened.

1. Close **all** terminals (and VS Code, if you use its terminal) and open a new PowerShell.
2. Run `cargo --version`. If it prints a version, run `pnpm tauri dev` again.
3. If it says `cargo` is not recognized, check whether `%USERPROFILE%\.cargo\bin\cargo.exe` exists:
   - **It doesn't exist:** Rust isn't installed. Do [1.1](#11-microsoft-c-build-tools) and [1.3](#13-rust) (`pnpm install` does not install Rust).
   - **It exists:** add it to `PATH` for this session with `$env:Path += ";$env:USERPROFILE\.cargo\bin"`, then run `pnpm tauri dev`. To fix it permanently, add `%USERPROFILE%\.cargo\bin` to your user `Path` under **Settings → System → About → Advanced system settings → Environment Variables**.

If it's `pnpm` that isn't recognized and you only have npm, see [Already have Node.js and npm, but not pnpm](#already-have-nodejs-and-npm-but-not-pnpm).

### `rustup could not choose a version of cargo to run` / `no default is configured`

rustup is installed but has no default toolchain. Run:

```powershell
rustup default stable-x86_64-pc-windows-msvc
```

### `requires rustc 1.xx or newer` / `feature ... is required` / `edition2024`

Your Rust is older than a dependency needs. Run `rustup update stable` and try again. If Rust wasn't installed with rustup, see [Already have Rust](#already-have-rust).

### `failed to download` / `failed to get ... as a dependency` / `spurious network error`

cargo couldn't reach crates.io. Check your internet connection, VPN or proxy and run the command again; downloads resume where they stopped. Behind a corporate proxy, set it for cargo in PowerShell first: `$env:HTTPS_PROXY = "http://proxy-host:port"`.

### `running scripts is disabled on this system`

PowerShell's execution policy is blocking `pnpm.ps1`. Allow scripts for your user:

```powershell
Set-ExecutionPolicy -Scope CurrentUser RemoteSigned
```

### `ERR_PNPM_LOCKFILE...` or `--frozen-lockfile` errors

Your pnpm version is too old. Run `corepack prepare pnpm@11.17.0 --activate` (or `npm install -g pnpm@11`) and try again. Don't drop `--frozen-lockfile`; that changes dependency versions.

### Path too long or "cannot find file" during the Rust build

Windows' 260-character path limit. Clone to a short path (`C:\dev\nostd`), and enable long paths in an **administrator** PowerShell:

```powershell
New-ItemProperty -Path "HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem" -Name LongPathsEnabled -Value 1 -PropertyType DWORD -Force
git config --global core.longpaths true
```

Restart the terminal afterwards.

### Build is extremely slow or files are "in use"

Antivirus (Windows Defender) scans every file Rust writes. Add an exclusion for the `nostd` folder: Windows Security → Virus & threat protection → Manage settings → Exclusions → Add a folder.

### `Access is denied (os error 5)` when rebuilding

An old nostd window is still running and holding `nostd.exe`. Close it (check Task Manager), then rebuild.

### Window opens blank or white

- WebView2 is missing or broken: reinstall it ([1.2](#12-webview2)).
- In `pnpm tauri dev`, the frontend dev server didn't start. Check the terminal for a Vite error, and that port **1420** isn't used by something else (`netstat -ano | findstr 1420`).
- Press **Ctrl+Shift+I** in the window to open DevTools and check the Console for errors.

### Agent provider shows as unavailable / "binary not found"

nostd only looks in the folders listed in [1.7](#17-agent-clis-for-the-agents-panel), not your whole `PATH`. Find where your CLI is:

```powershell
where.exe claude
where.exe codex
```

If it's somewhere else (e.g. installed with Scoop or nvm-windows), either reinstall with the native installer or `npm install -g`, or copy/link it into `%USERPROFILE%\.local\bin`. Restart nostd after.

### Agent starts but fails immediately, or "batch file arguments are invalid"

Agent CLIs installed with npm are `.cmd` scripts, and Rust refuses to pass some characters to `.cmd` files for security reasons. For Claude, switch to the native installer (`irm https://claude.ai/install.ps1 | iex`), which installs a real `claude.exe`. Also check the CLI works by itself: run `claude` or `codex` in the same folder in a normal terminal and sign in.

### Git features show "Git error" or Git isn't detected

Make sure Git for Windows is installed in its default location ([1.5](#15-git-for-windows)). Opening a folder that isn't a Git repo is fine. Git features are just disabled there, and agents run directly in the folder.

### Terminal panel doesn't open

nostd only starts `C:\Windows\System32\cmd.exe`, `C:\Program Files\PowerShell\7\pwsh.exe` or `C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe`. It uses your `COMSPEC` (normally `cmd.exe`) if that's one of them. If none of these exist at those paths, the terminal won't start. Type `powershell` or `pwsh` inside `cmd.exe` to switch shells.

### Resetting the app's data

Settings, sessions and the database are stored in `%APPDATA%\io.github.rockyru.nostd\` (and possibly `%LOCALAPPDATA%\io.github.rockyru.nostd\`). Close nostd and delete or rename that folder to start fresh. Saved API keys are in Windows Credential Manager.

---

## Reporting problems

Send the following:

1. What you did and what happened (a screenshot helps).
2. The **full** terminal output from `pnpm tauri dev`, from the first error onwards. Don't just send the last line.
3. Any red errors from the DevTools Console (**Ctrl+Shift+I**).
4. The output of:
   ```powershell
   rustup show
   node --version
   pnpm --version
   git --version
   winver
   ```
