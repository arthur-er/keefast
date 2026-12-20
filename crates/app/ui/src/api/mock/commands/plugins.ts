// The mock's Plugin commands: installing, enabling and removing Plugins, and their facets.

import type { Commands } from "@/api/backend";
import { command, MockError } from "../command";
import type { MockContext } from "../context";
import { facetTemplates, formatOwned, validateOwned } from "../plugins";

/** The Plugin commands, over the mock's shared state. */
export function pluginCommands(ctx: MockContext) {
  return {
    listPlugins: command(() => ctx.plugins.list()),
    choosePluginPackage: command(() => ctx.plugins.choose()),
    // A dropped package is offered as a chosen one is: whichever the Plugin scene says.
    inspectPluginPackage: command((path: string) => {
      if (!path.toLowerCase().endsWith(".kfplugin")) throw new MockError("invalid", "Only a keefast Plugin package (.kfplugin) installs a Plugin.");
      const offer = ctx.plugins.choose();
      if (!offer) throw new MockError("cancelled", "Cancelled.");
      return offer;
    }),
    installPlugin: command((path: string, digest: string) => ctx.plugins.install(path, digest)),
    setPluginEnabled: command((id: string, enabled: boolean) => ctx.plugins.setEnabled(id, enabled)),
    removePlugin: command((id: string) => ctx.plugins.remove(id)),
    listFacets: command(() => facetTemplates(ctx.plugins.runs)),
    formatOwnedField: command(async (plugin, facet, key, value) => {
      const formatted = await formatOwned(plugin, facet, key, value, ctx.plugins.runs);
      if (formatted === null) throw new MockError("notFound", "That Plugin isn't installed.");
      return formatted;
    }),
    validateOwnedField: command(async (plugin, facet, key, value) => {
      const problem = await validateOwned(plugin, facet, key, value, ctx.plugins.runs);
      if (problem === undefined) throw new MockError("notFound", "That Plugin isn't installed.");
      return problem;
    }),
  } satisfies Partial<Commands>;
}
