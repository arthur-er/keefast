// A revealed password in Large Type, and coloured by kind of character as the password generator
// colours it: big enough to read across a room or type onto another device, every character in a
// numbered cell so 0 and O, 1, l and I can be told apart and counted.
//
// A secret shown this big only shows on an explicit action, and goes on Escape, when the window
// is left and when its Vault locks (ADR 0004). It lives in this component's props only: nothing
// writes it anywhere.

import { useEffect } from "react";

import { Dialog } from "@/kit";
import { useOnLock } from "@/shell/hooks";
import { segments } from "@/screens/password-generator/generator";

/** The class the generator's preview colours a character by: digits, symbols, or letters. */
function kindOf(char: string): "d" | "s" | undefined {
  const [segment] = segments(char, { mode: "characters", passphrase: { words: 0, separator: "", capitalize: false, digit: false } });
  return segment?.kind === "digit" ? "d" : segment?.kind === "symbol" ? "s" : undefined;
}

/** A password coloured as the generator colours it: digits and symbols apart from letters. */
export function ColouredPassword({ password }: { password: string }) {
  return (
    <>
      {segments(password, { mode: "characters", passphrase: { words: 0, separator: "", capitalize: false, digit: false } }).map((segment, index) => (
        <span key={index} className={segment.kind === "digit" ? "d" : segment.kind === "symbol" ? "s" : undefined}>
          {segment.text}
        </span>
      ))}
    </>
  );
}

export function LargeType({ title, password, vault, onClose }: { title: string; password: string; vault: number; onClose: () => void }) {
  useOnLock(onClose, vault);
  useEffect(() => {
    window.addEventListener("blur", onClose);
    return () => window.removeEventListener("blur", onClose);
  }, [onClose]);
  return (
    <Dialog open onOpenChange={(open) => !open && onClose()} title={`Password of ${title}`} description="Esc closes it." className="vb-large-dialog">
      <div className="vb-large" aria-label="Password in Large Type">
        {[...password].map((char, index) => (
          <span key={index} className="cell">
            <span className={kindOf(char)}>{char === " " ? "␣" : char}</span>
            <span className="at">{index + 1}</span>
          </span>
        ))}
      </div>
    </Dialog>
  );
}
