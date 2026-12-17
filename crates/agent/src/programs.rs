//! The programs `keefast-agent run` starts, as Agent access decisions know them (ADR 0012).
//!
//! A decision names a program by its executable's name, wherever it is and whatever the
//! platform adds to it, so allowing `gh` allows `/usr/bin/gh` and `C:\Tools\gh.exe` alike.
//!
//! Shells and interpreters run whatever they are told, so allowing one for good would allow
//! anything: decisions for them are never remembered, and they ask every time. "Shells and
//! interpreters" here means every program that allowing amounts to allowing any program, as part
//! of its ordinary job: it runs code or a command it is handed, or commands a project's own files
//! define. So `cargo`, `just`, `make`, `npm`, `vim`, `tmux`, `ssh`, `docker`, `sudo` and `setsid`
//! are on the list beside `bash` and `python`. A listed name followed by a version, such as
//! `ruby3.2`, `node-20` or `pip3`, is the same program.
//!
//! A program with a narrow job that merely has an option to run something else stays off the
//! list, and stays rememberable: `sed`, `rsync`, `tar`, `curl`, `scp`, `sftp`, `psql`, `mysql`,
//! `sqlite3`, `less`, `man`, `openssl` and their like. Database clients and `curl` with a
//! password are a main use of `run`, and asking for them every time would teach the user to stop
//! reading the prompt. Their prompt shows the command line whole, so `rsync -e 'sh -c …'` is
//! there to read the first time.
//!
//! The list is fixed and matched on the executable's name, which is whatever the Agent says it
//! is: a guard against accidents and prompt injection, not a boundary against a stolen token
//! (ADR 0012, "Approvals per program are best effort"). It can't be complete, which is why the
//! Agent's command line is shown whole when it asks.

/// The name decisions know `program` by: its executable's file name, without a Windows
/// executable extension.
pub fn program_name(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program);
    let lower = name.to_ascii_lowercase();
    for extension in [".exe", ".com", ".cmd", ".bat"] {
        if lower.ends_with(extension) && name.len() > extension.len() {
            return name[..name.len() - extension.len()].to_owned();
        }
    }
    name.to_owned()
}

/// Programs that allowing amounts to allowing any program, by lowercase name.
const NEVER_REMEMBERED: &[&str] = &[
    // Shells: they run the commands they are given.
    "sh",
    "bash",
    "rbash",
    "zsh",
    "fish",
    "dash",
    "ash",
    "ksh",
    "mksh",
    "oksh",
    "loksh",
    "pdksh",
    "yash",
    "osh",
    "ysh",
    "csh",
    "tcsh",
    "nu",
    "elvish",
    "xonsh",
    "ion",
    "busybox",
    "toybox",
    "pwsh",
    "powershell",
    "powershell_ise",
    "cmd",
    "wsl",
    "git-bash",
    // Interpreters, runtimes and their package runners: they run the code they are given, or
    // fetch and run a package's.
    "node",
    "nodejs",
    "deno",
    "bun",
    "bunx",
    "npx",
    "pnpx",
    "ts-node",
    "tsx",
    "corepack",
    "ruby",
    "irb",
    "erb",
    "jruby",
    "perl",
    "php",
    "tclsh",
    "wish",
    "expect",
    "osascript",
    "wscript",
    "cscript",
    "r",
    "rscript",
    "octave",
    "julia",
    "guile",
    "racket",
    "sbcl",
    "clisp",
    "clojure",
    "clj",
    "ghci",
    "runghc",
    "runhaskell",
    "ocaml",
    "elixir",
    "iex",
    "erl",
    "escript",
    "java",
    "jshell",
    "groovy",
    "scala",
    "kotlin",
    "swift",
    "dotnet",
    "go",
    "awk",
    "gawk",
    "mawk",
    "nawk",
    "uv",
    "uvx",
    "pip",
    "pipx",
    "pipenv",
    "poetry",
    "pdm",
    "hatch",
    "rye",
    "conda",
    "mamba",
    "micromamba",
    "pixi",
    // Version managers, which run a command under the version they pick.
    "mise",
    "asdf",
    "pyenv",
    "rbenv",
    "nodenv",
    "fnm",
    "volta",
    "direnv",
    // Programs whose job is to start another: under another user, priority, namespace, sandbox,
    // terminal or schedule, or watched, traced or retried.
    "env",
    "xargs",
    "parallel",
    "exec",
    "start",
    "sudo",
    "doas",
    "su",
    "runuser",
    "pkexec",
    "run0",
    "sg",
    "setpriv",
    "nohup",
    "setsid",
    "nice",
    "ionice",
    "chrt",
    "taskset",
    "numactl",
    "prlimit",
    "stdbuf",
    "unbuffer",
    "script",
    "rlwrap",
    "timeout",
    "time",
    "hyperfine",
    "flock",
    "watch",
    "entr",
    "watchexec",
    "find",
    "at",
    "batch",
    "chroot",
    "nsenter",
    "unshare",
    "systemd-run",
    "systemd-nspawn",
    "fakeroot",
    "faketime",
    "bwrap",
    "firejail",
    "sandbox-exec",
    "tini",
    "dumb-init",
    "caffeinate",
    "arch",
    "xvfb-run",
    "torsocks",
    "proxychains",
    "dtach",
    "abduco",
    "socat",
    "nix",
    "nix-shell",
    "strace",
    "ltrace",
    "gdb",
    "lldb",
    "valgrind",
    "perf",
    // The same on Windows.
    "runas",
    "forfiles",
    "mshta",
    "rundll32",
    "psexec",
    "schtasks",
    "winrs",
    "wt",
    "conhost",
    // Terminals, which start the command they are given.
    "xterm",
    "gnome-terminal",
    "konsole",
    "alacritty",
    "kitty",
    "wezterm",
    // Remote and container launchers: they run a command on another machine or in a container.
    "ssh",
    "autossh",
    "sshpass",
    "mosh",
    "rsh",
    "docker",
    "docker-compose",
    "podman",
    "podman-compose",
    "nerdctl",
    "buildah",
    "kubectl",
    "oc",
    "crictl",
    "ctr",
    "flatpak",
    "flatpak-spawn",
    "toolbox",
    "distrobox",
    "lxc",
    "incus",
    "machinectl",
    "vagrant",
    // Task runners and build tools, which run what a project's files say: a package.json script,
    // a Makefile, a build script, a git alias or hook.
    "git",
    "npm",
    "pnpm",
    "yarn",
    "yarnpkg",
    "make",
    "gmake",
    "bmake",
    "nmake",
    "just",
    "task",
    "go-task",
    "cargo",
    "gradle",
    "gradlew",
    "mvn",
    "mvnw",
    "ant",
    "msbuild",
    "sbt",
    "lein",
    "mix",
    "rebar3",
    "rake",
    "bundle",
    "bundler",
    "gem",
    "composer",
    "ninja",
    "cmake",
    "ctest",
    "meson",
    "scons",
    "bazel",
    "bazelisk",
    "buck",
    "buck2",
    "pants",
    "tox",
    "nox",
    "invoke",
    "stack",
    "cabal",
    "opam",
    "dune",
    "zig",
    "turbo",
    "nx",
    "lerna",
    "grunt",
    "gulp",
    // Editors and terminal multiplexers, which run commands as part of their job.
    "vi",
    "vim",
    "vimdiff",
    "gvim",
    "nvim",
    "view",
    "ex",
    "ed",
    "emacs",
    "emacsclient",
    "tmux",
    "screen",
    "byobu",
    "zellij",
];

/// Prefixes of interpreters whose every variant is one: `python3.12`, `pythonw`, `pypy3`,
/// `luajit`.
const NEVER_REMEMBERED_PREFIXES: &[&str] = &["python", "pypy", "lua"];

/// Whether `program` is a shell or interpreter, whose decisions are never remembered: a listed
/// name, or one followed by a version (an optional `-`, then digits and dots), or a name with a
/// listed prefix.
pub fn is_shell_or_interpreter(program: &str) -> bool {
    let name = program_name(program).to_ascii_lowercase();
    let listed = |name: &str| NEVER_REMEMBERED.contains(&name);
    listed(&name)
        || without_version(&name).is_some_and(listed)
        || NEVER_REMEMBERED_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
}

/// `name` without a version at its end: `ruby` for `ruby3.2`, `node` for `node-20`. `None` when
/// it doesn't end in one.
fn without_version(name: &str) -> Option<&str> {
    let base = name.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.');
    let version = &name[base.len()..];
    if !version.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some(base.strip_suffix('-').unwrap_or(base))
}
