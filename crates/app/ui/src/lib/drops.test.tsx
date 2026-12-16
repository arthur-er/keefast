import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { FilesDropped } from "@/bindings";

vi.mock("@/api", () => ({ onEvent: vi.fn() }));

const { allPictures, routeDrop, setDropFallback, useDropZone } = await import("./drops");

function Zone({ label, accepts, onDrop }: { label: string; accepts?: (names: string[]) => boolean; onDrop: (drop: FilesDropped) => void }) {
  const zone = useDropZone({ accepts, onDrop });
  return (
    <div {...zone.props}>
      <span>{label}</span>
    </div>
  );
}

const drop = (names: string[]): FilesDropped => ({ drop: 7, at: { x: 10, y: 10 }, names });

/** Has the drop land on `element`. */
function landOn(element: Element | null) {
  document.elementFromPoint = () => element;
}

afterEach(() => {
  cleanup();
  setDropFallback(null);
});

describe("a dropped file", () => {
  it("goes to the zone it lands on, and not to the window", () => {
    const attach = vi.fn();
    const window = vi.fn();
    setDropFallback(window);
    render(<Zone label="Attachments" onDrop={attach} />);
    landOn(screen.getByText("Attachments"));

    expect(routeDrop(drop(["notes.txt"]))).toBe("zone");
    expect(attach).toHaveBeenCalledWith(drop(["notes.txt"]));
    expect(window).not.toHaveBeenCalled();
  });

  it("dropped on a zone that turns it down goes nowhere", () => {
    const qr = vi.fn();
    const window = vi.fn();
    setDropFallback(window);
    render(<Zone label="TOTP" accepts={allPictures} onDrop={qr} />);
    landOn(screen.getByText("TOTP"));

    expect(routeDrop(drop(["Personal.kdbx"]))).toBe("none");
    expect(qr).not.toHaveBeenCalled();
    expect(window).not.toHaveBeenCalled();
  });

  it("goes to the window's fallback when it lands on no zone", () => {
    const window = vi.fn();
    setDropFallback(window);
    render(<Zone label="Attachments" onDrop={vi.fn()} />);
    landOn(document.body);

    expect(routeDrop(drop(["Personal.kdbx"]))).toBe("fallback");
    expect(window).toHaveBeenCalledOnce();
  });

  it("goes nowhere once its zone is gone", () => {
    const attach = vi.fn();
    const { unmount } = render(<Zone label="Attachments" onDrop={attach} />);
    const element = screen.getByText("Attachments");
    unmount();
    landOn(element);

    expect(routeDrop(drop(["notes.txt"]))).toBe("none");
    expect(attach).not.toHaveBeenCalled();
  });
});

describe("pictures", () => {
  it("are told by their names", () => {
    expect(allPictures(["qr.png", "Shot.JPEG"])).toBe(true);
    expect(allPictures(["qr.png", "notes.txt"])).toBe(false);
    expect(allPictures([])).toBe(false);
  });
});
