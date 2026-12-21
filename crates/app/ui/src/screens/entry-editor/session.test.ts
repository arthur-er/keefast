import { afterEach, describe, expect, it, vi } from "vitest";

// Telling the backend about the Entry editor's draft (`reportDraft`). Each test loads the module
// afresh, as a reloaded window does, so what it last told the backend starts unknown.

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => String(error),
  api: { setEditorDraft: vi.fn(async () => null) },
}));
vi.mock("@/kit", () => ({ toast: vi.fn() }));

async function fresh() {
  vi.resetModules();
  const { api } = await import("@/api");
  const { reportDraft } = await import("./session");
  vi.mocked(api.setEditorDraft).mockClear();
  return { api, reportDraft };
}

afterEach(() => vi.restoreAllMocks());

describe("reporting the Entry editor's draft", () => {
  it("tells a reloaded window's first report, no draft included, so the backend drops one it kept", async () => {
    const { api, reportDraft } = await fresh();

    reportDraft(null);

    expect(api.setEditorDraft).toHaveBeenCalledWith(null);
  });

  it("clears a draft the window before kept once it loads, unless the editor spoke first", async () => {
    const { api, reportDraft } = await fresh();
    const { reportNoDraftYet } = await import("./session");

    reportNoDraftYet();
    reportDraft("GitHub");
    reportNoDraftYet();

    expect(vi.mocked(api.setEditorDraft).mock.calls).toEqual([[null], ["GitHub"]]);
  });

  it("tells each change once", async () => {
    const { api, reportDraft } = await fresh();

    reportDraft("GitHub");
    reportDraft("GitHub");
    reportDraft(null);

    expect(vi.mocked(api.setEditorDraft).mock.calls).toEqual([["GitHub"], [null]]);
  });

  it("tells the same draft again after a report failed", async () => {
    const { api, reportDraft } = await fresh();
    vi.mocked(api.setEditorDraft).mockRejectedValueOnce(new Error("gone"));

    reportDraft("GitHub");
    await vi.waitFor(() => expect(api.setEditorDraft).toHaveBeenCalledTimes(1));
    await Promise.resolve();
    await Promise.resolve();
    reportDraft("GitHub");

    expect(api.setEditorDraft).toHaveBeenCalledTimes(2);
  });
});
