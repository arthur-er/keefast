// The mock's workspace commands: the snapshot, the launch, the view.

import type { Commands } from "@/api/backend";
import type { Scope, View } from "@/bindings";
import { command } from "../command";
import type { MockContext } from "../context";

/** The workspace commands, over the mock's shared state. */
export function workspaceCommands(ctx: MockContext) {
  const { changed, vault, readable, snapshot } = ctx;

  return {
    getWorkspace: command(() => snapshot()),
    getLaunch: command(() => structuredClone(ctx.state.launch)),
    setView: command((view: View) => {
      ctx.state.view = view;
      changed();
      return ctx.state.revision;
    }),
    noteActivity: command(() => null),
    groupForNewItems: command((scope: Scope) => {
      const v =
        scope.kind === "vault" || scope.kind === "group"
          ? vault(scope.vault)
          : readable().length === 1
            ? readable()[0]!
            : null;
      if (!v) return null;
      const g = scope.kind === "group" ? scope.group : v.groups.find((x) => x.parent === null)!.id;
      return { vault: v.id, group: g };
    }),
  } satisfies Partial<Commands>;
}
