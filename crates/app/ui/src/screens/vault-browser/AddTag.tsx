// The `+` after an Entry's tags in its detail: a small field that adds what is typed to the
// Entry's tags on Enter, without opening the editor, offering the Vaults' tags as it is typed
// (and all of them before), as the editor's tag field does. Commas separate several.

import { useRef, useState } from "react";
import { Plus } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { EntryDetail as Entry } from "@/bindings";
import { useWorkspace } from "@/api/queries";
import { Popover, PopoverAnchor, toast } from "@/kit";
import { tagOptions } from "@/screens/entry-editor/draft";
import { TagSuggestions } from "@/screens/entry-editor/Props";
import { useTagColor } from "@/shell/tagColors";

export function AddTag({ entry }: { entry: Entry }) {
  const known = useWorkspace().data?.tags ?? [];
  const colorOf = useTagColor();
  const [adding, setAdding] = useState(false);
  const [text, setText] = useState("");
  // The tag offered that Enter picks, once the arrow keys chose one.
  const [active, setActive] = useState(-1);
  const field = useRef<HTMLLabelElement>(null);
  // Enter closes the field, which may blur it too: the tags are added once.
  const open = useRef(false);
  open.current = adding;
  const offered = adding ? tagOptions(text, known, entry.tags).filter((option) => !option.create) : [];
  const close = () => {
    open.current = false;
    setAdding(false);
    setText("");
    setActive(-1);
  };
  const add = async (value = text) => {
    const typed = value.trim();
    if (!open.current) return;
    close();
    if (!typed) return;
    try {
      await api.addTags(entry.vault, entry.id, typed);
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  /** Adds `tag` in place of what was being typed after the last comma. */
  const pick = (tag: string) => {
    const earlier = text.split(/[,;]/).slice(0, -1);
    void add([...earlier, tag].join(","));
  };
  if (!adding) {
    return (
      <button type="button" className="btn ghost sm icon vb-tag-add" aria-label="Add tag" title="Add tag" onClick={() => setAdding(true)}>
        <Plus />
      </button>
    );
  }
  return (
    <Popover open={offered.length > 0}>
      <PopoverAnchor asChild>
        <label ref={field} className="input vb-tag-input">
          <input
            autoFocus
            aria-label="New tag"
            placeholder="Tag"
            value={text}
            spellCheck={false}
            autoComplete="off"
            onChange={(event) => {
              setText(event.target.value);
              setActive(-1);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                if (offered[active]) pick(offered[active].tag);
                else void add();
              } else if (event.key === "Escape") {
                event.preventDefault();
                close();
              } else if ((event.key === "ArrowDown" || event.key === "ArrowUp") && offered.length) {
                event.preventDefault();
                setActive((at) => (at + (event.key === "ArrowDown" ? 1 : offered.length - 1 + (at < 0 ? 1 : 0))) % offered.length);
              }
            }}
            onBlur={() => void add()}
          />
        </label>
      </PopoverAnchor>
      <TagSuggestions
        offered={offered}
        active={active}
        colorOf={(tag) => colorOf(entry.vault, tag)}
        anchor={() => field.current}
        onActive={setActive}
        onPick={pick}
      />
    </Popover>
  );
}
