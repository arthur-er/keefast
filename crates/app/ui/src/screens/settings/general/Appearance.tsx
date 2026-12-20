// General Settings' Appearance section: the Theme, as tiles that show each one's colours.

import { api } from "@/api";
import type { Theme } from "@/bindings";
import { useOsDark } from "@/lib/theme";
import { cn } from "@/lib/utils";

import { Hl } from "../SettingsLayout";
import type { GeneralSection } from "./section";

export const appearance: GeneralSection = ({ settings, change }) => ({
  id: "appearance",
  name: "Appearance",
  cards: [[{ id: "theme", search: "Theme System Dark Light appearance colour color mode System follows your desktop's light or dark mode", render: () => <ThemeBlock theme={settings.theme} onChange={(theme) => change({ theme }, () => api.setTheme(theme))} /> }]],
});

const THEMES: readonly { value: Theme; name: string }[] = [
  { value: "system", name: "System" },
  { value: "dark", name: "Dark" },
  { value: "light", name: "Light" },
];

function ThemeBlock({ theme, onChange }: { theme: Theme; onChange: (theme: Theme) => void }) {
  const osDark = useOsDark();
  return (
    <div className="set-block">
      <div className="hstack mb-3">
        <span className="font-medium">
          <Hl>Theme</Hl>
        </span>
        <span className="spacer" />
        <span className="hint">
          <Hl>System follows your desktop's light or dark mode</Hl>
        </span>
      </div>
      <div className="themes" role="radiogroup" aria-label="Theme">
        {THEMES.map((option) => {
          const on = option.value === theme;
          return (
            <button key={option.value} type="button" role="radio" aria-checked={on} className={cn("theme-tile", on && "is-on")} onClick={() => onChange(option.value)}>
              <div className="pv">
                {option.value === "light" ? <Mini kind="pv-light" /> : <Mini kind="pv-dark" />}
                {option.value === "system" && <Mini kind="pv-light split" />}
              </div>
              <div className="cap">
                <span className={cn("radio", on && "is-on")} />
                {option.name}
                {option.value === "system" && <span className="subtle">{osDark ? "Dark now" : "Light now"}</span>}
              </div>
            </button>
          );
        })}
      </div>
    </div>
  );
}

/** A tiny window in a theme's colours. */
function Mini({ kind }: { kind: string }) {
  return (
    <div className={`mini ${kind}`} aria-hidden>
      <div className="ms">
        <i className="sel" style={{ width: "70%" }} />
        <i style={{ width: "55%" }} />
        <i style={{ width: "80%" }} />
        <i style={{ width: "45%" }} />
      </div>
      <div className="mm">
        <div className="r"><b /><i /></div>
        <div className="r sel"><b /><i /></div>
        <div className="r"><b /><i style={{ flex: 0.6 }} /></div>
        <div className="r"><b /><i style={{ flex: 0.8 }} /></div>
      </div>
    </div>
  );
}
