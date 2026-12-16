import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { QuickTile } from "./EntryDetail";
import { FieldRow } from "./FieldRow";

// Clicking a field's value copies it, in the field rows as on the quick tiles, but not the click
// that ends dragging out a selection of it.

afterEach(() => {
  window.getSelection()?.removeAllRanges();
  cleanup();
});

/** Selects some of `element`'s text, as dragging over it does. */
function select(element: Element) {
  const text = element.firstChild!;
  const range = document.createRange();
  range.setStart(text, 0);
  range.setEnd(text, 3);
  window.getSelection()!.removeAllRanges();
  window.getSelection()!.addRange(range);
}

function row(onCopy = vi.fn()) {
  render(
    <FieldRow label="Username" onCopy={onCopy} actions={<button type="button">Open</button>}>
      <span className="val">octocat</span>
    </FieldRow>,
  );
  return { onCopy, value: screen.getByText("octocat") };
}

describe("a field row", () => {
  it("copies when its value is clicked", () => {
    const { onCopy, value } = row();

    fireEvent.click(value);

    expect(onCopy).toHaveBeenCalledTimes(1);
  });

  it("doesn't copy with the click that ends selecting some of its value", () => {
    const { onCopy, value } = row();

    select(value);
    fireEvent.click(value);

    expect(onCopy).not.toHaveBeenCalled();
  });

  it("leaves a button of its own to do what it does", () => {
    const { onCopy } = row();

    fireEvent.click(screen.getByRole("button", { name: "Open" }));

    expect(onCopy).not.toHaveBeenCalled();
  });
});

describe("a quick tile", () => {
  function tile(onCopy = vi.fn()) {
    render(
      <QuickTile label="Username" icon={null} shortcut="Ctrl B" copied={false} onCopy={onCopy}>
        <span>octocat</span>
      </QuickTile>,
    );
    return { onCopy, value: screen.getByText("octocat") };
  }

  it("copies when clicked", () => {
    const { onCopy, value } = tile();

    fireEvent.click(value);

    expect(onCopy).toHaveBeenCalledTimes(1);
  });

  it("doesn't copy with the click that ends selecting some of its value", () => {
    const { onCopy, value } = tile();

    select(value);
    fireEvent.click(value);

    expect(onCopy).not.toHaveBeenCalled();
  });
});
