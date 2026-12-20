// General Settings' Password generator section. Its form has its own file,
// `../GeneratorSettings.tsx`.

import { GeneratorSettings } from "../GeneratorSettings";
import type { GeneralSection } from "./section";

export const passwordGenerator: GeneralSection = ({ settings }) => ({
  id: "generator",
  name: "Password generator",
  desc: "keefast and the Companion extension generate passwords with these settings.",
  cards: [[{ id: "generator", search: "Password generator length characters passphrase words separator symbols look-alikes defaults", render: () => <GeneratorSettings options={settings.generator} /> }]],
});
