import { describe, expect, it } from "vitest";

import { isShellOrInterpreter } from "./programs";

describe("the mock's shells and interpreters", () => {
  it.each(["bash", "/usr/bin/ruby3.2", "node-20", "PHP8.2.EXE", "pip3", "python3.12", "luajit", "cargo", "just", "vim", "tmux", "setsid"])(
    "knows %s as one, as the backend does",
    (program) => expect(isShellOrInterpreter(program)).toBe(true),
  );

  it.each(["gh", "curl", "sed", "rsync", "psql", "nodemon", "gitleaks", "gopls", "gofmt"])("remembers %s, as the backend does", (program) =>
    expect(isShellOrInterpreter(program)).toBe(false),
  );
});
