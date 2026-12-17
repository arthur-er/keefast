// The shells and interpreters the mock's Agent prompts and Entry editor know, kept in step with
// the backend's list (crates/agent/src/programs.rs): programs that allowing amounts to allowing
// any program, as part of their ordinary job. Decisions for them are never remembered.

/** Programs that allowing amounts to allowing any program, by lowercase name. */
const NEVER_REMEMBERED = new Set([
  // Shells: they run the commands they are given.
  "sh", "bash", "rbash", "zsh", "fish", "dash", "ash", "ksh", "mksh", "oksh", "loksh", "pdksh", "yash",
  "osh", "ysh", "csh", "tcsh", "nu", "elvish", "xonsh", "ion", "busybox", "toybox", "pwsh", "powershell",
  "powershell_ise", "cmd", "wsl", "git-bash",
  // Interpreters, runtimes and their package runners: they run the code they are given, or
  // fetch and run a package's.
  "node", "nodejs", "deno", "bun", "bunx", "npx", "pnpx", "ts-node", "tsx", "corepack", "ruby", "irb", "erb",
  "jruby", "perl", "php", "tclsh", "wish", "expect", "osascript", "wscript", "cscript", "r", "rscript",
  "octave", "julia", "guile", "racket", "sbcl", "clisp", "clojure", "clj", "ghci", "runghc", "runhaskell",
  "ocaml", "elixir", "iex", "erl", "escript", "java", "jshell", "groovy", "scala", "kotlin", "swift",
  "dotnet", "go", "awk", "gawk", "mawk", "nawk", "uv", "uvx", "pip", "pipx", "pipenv", "poetry", "pdm",
  "hatch", "rye", "conda", "mamba", "micromamba", "pixi",
  // Version managers, which run a command under the version they pick.
  "mise", "asdf", "pyenv", "rbenv", "nodenv", "fnm", "volta", "direnv",
  // Programs whose job is to start another: under another user, priority, namespace, sandbox,
  // terminal or schedule, or watched, traced or retried.
  "env", "xargs", "parallel", "exec", "start", "sudo", "doas", "su", "runuser", "pkexec", "run0", "sg",
  "setpriv", "nohup", "setsid", "nice", "ionice", "chrt", "taskset", "numactl", "prlimit", "stdbuf",
  "unbuffer", "script", "rlwrap", "timeout", "time", "hyperfine", "flock", "watch", "entr", "watchexec",
  "find", "at", "batch", "chroot", "nsenter", "unshare", "systemd-run", "systemd-nspawn", "fakeroot",
  "faketime", "bwrap", "firejail", "sandbox-exec", "tini", "dumb-init", "caffeinate", "arch", "xvfb-run",
  "torsocks", "proxychains", "dtach", "abduco", "socat", "nix", "nix-shell", "strace", "ltrace", "gdb",
  "lldb", "valgrind", "perf",
  // The same on Windows.
  "runas", "forfiles", "mshta", "rundll32", "psexec", "schtasks", "winrs", "wt", "conhost",
  // Terminals, which start the command they are given.
  "xterm", "gnome-terminal", "konsole", "alacritty", "kitty", "wezterm",
  // Remote and container launchers: they run a command on another machine or in a container.
  "ssh", "autossh", "sshpass", "mosh", "rsh", "docker", "docker-compose", "podman", "podman-compose",
  "nerdctl", "buildah", "kubectl", "oc", "crictl", "ctr", "flatpak", "flatpak-spawn", "toolbox", "distrobox",
  "lxc", "incus", "machinectl", "vagrant",
  // Task runners and build tools, which run what a project's files say: a package.json script,
  // a Makefile, a build script, a git alias or hook.
  "git", "npm", "pnpm", "yarn", "yarnpkg", "make", "gmake", "bmake", "nmake", "just", "task", "go-task",
  "cargo", "gradle", "gradlew", "mvn", "mvnw", "ant", "msbuild", "sbt", "lein", "mix", "rebar3", "rake",
  "bundle", "bundler", "gem", "composer", "ninja", "cmake", "ctest", "meson", "scons", "bazel", "bazelisk",
  "buck", "buck2", "pants", "tox", "nox", "invoke", "stack", "cabal", "opam", "dune", "zig", "turbo", "nx",
  "lerna", "grunt", "gulp",
  // Editors and terminal multiplexers, which run commands as part of their job.
  "vi", "vim", "vimdiff", "gvim", "nvim", "view", "ex", "ed", "emacs", "emacsclient", "tmux", "screen",
  "byobu", "zellij",
]);

/** Prefixes of interpreters whose every variant is one: `python3.12`, `pythonw`, `pypy3`, `luajit`. */
const NEVER_REMEMBERED_PREFIXES = ["python", "pypy", "lua"];

/** The name decisions know `program` by: its executable's file name, without a Windows executable extension. */
export function programName(program: string): string {
  const name = program.split(/[\\/]/).pop()!;
  return name.replace(/(?<=.)\.(exe|com|cmd|bat)$/i, "");
}

/**
 * Whether `program` is a shell or interpreter, whose decisions are never remembered: a listed name, or one followed
 * by a version (an optional `-`, then digits and dots), or a name with a listed prefix.
 */
export function isShellOrInterpreter(program: string): boolean {
  const name = programName(program).toLowerCase();
  const unversioned = /^(.*?)-?\d[\d.]*$/.exec(name)?.[1];
  return (
    NEVER_REMEMBERED.has(name) ||
    (unversioned !== undefined && NEVER_REMEMBERED.has(unversioned)) ||
    NEVER_REMEMBERED_PREFIXES.some((prefix) => name.startsWith(prefix))
  );
}
