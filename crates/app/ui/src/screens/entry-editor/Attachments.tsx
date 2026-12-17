// Entry editor A's Attachments: add (picked, or dropped on the section from the desktop),
// preview inline, save and remove, after asking. Attachments have commands of their own, so each
// change applies to the Entry at once (keeping the version it replaces in History) rather than
// waiting for "Done". A New Entry's files are staged in the backend, and attached once it is
// created; they never come to the UI.

import { useEffect, useRef, useState } from "react";
import { File, FileImage, FileKey, FileText, Paperclip, Plus, Trash2, X } from "lucide-react";
import { useQuery } from "@tanstack/react-query";

import { api, errorMessage } from "@/api";
import type { AttachmentView, EntryDetail, StagedAttachment, StagedFiles } from "@/bindings";
import { Button, IconButton, toast } from "@/kit";
import { useDropZone } from "@/lib/drops";
import { formatSize } from "@/lib/format";
import { cn } from "@/lib/utils";
import { useShell } from "@/shell/state";

export type StagedFile = StagedAttachment;

function fileIcon(attachment: AttachmentView) {
  if (attachment.preview === "image") return FileImage;
  if (attachment.preview === "text") return FileText;
  return /\.(pub|key|pem|asc)$|^id_/i.test(attachment.name) ? FileKey : File;
}

/** `entry` is `null` for a new Entry, whose files are `staged` until it is created. `applyNow`
 * runs the changes, which apply to the Entry at once, for the editor to know they are its own. */
export function Attachments({
  entry,
  applyNow,
  staged,
  onStaged,
}: {
  entry: EntryDetail | null;
  applyNow: <T>(run: () => Promise<T>) => Promise<T>;
  staged: StagedFile[];
  onStaged: (files: StagedFile[]) => void;
}) {
  const { actions } = useShell();
  const [previewing, setPreviewing] = useState<number | null>(null);
  const attachments = entry?.attachments ?? [];
  // Files staged and never attached are forgotten when the editor closes.
  const latestStaged = useRef(staged);
  latestStaged.current = staged;
  useEffect(
    () => () => {
      const ids = latestStaged.current.map((file) => file.id);
      if (ids.length) void api.discardStaged(ids).catch(() => {});
    },
    [],
  );
  const attached = (added: { added: string[]; errors: string[] }) => {
    if (added.added.length) {
      toast(added.added.length === 1 ? `Attached ${added.added[0]}` : `Attached ${added.added.length} files`, { icon: Paperclip });
    }
    for (const error of added.errors) toast(error, { icon: "error" });
  };
  const stageNew = (files: StagedFiles) => {
    if (files.staged.length) onStaged([...latestStaged.current, ...files.staged]);
    for (const error of files.errors) toast(error, { icon: "error" });
  };
  const add = async () => {
    try {
      if (entry) attached(await applyNow(() => api.addAttachments(entry.vault, entry.id)));
      else stageNew(await api.stageAttachments());
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  const drop = useDropZone({
    onDrop: async (dropped) => {
      try {
        const files = await api.stageDroppedFiles(dropped.drop);
        if (!entry) return stageNew(files);
        for (const error of files.errors) toast(error, { icon: "error" });
        const ids = files.staged.map((file) => file.id);
        // Discarded whatever happens: attached, they are gone from the stage already.
        if (ids.length) attached(await applyNow(() => api.attachStaged(entry.vault, entry.id, ids)).finally(() => void api.discardStaged(ids).catch(() => {})));
      } catch (error) {
        toast(errorMessage(error), { icon: "error" });
      }
    },
  });
  const remove = (attachment: AttachmentView) => {
    if (!entry) return;
    actions.confirm({
      title: `Remove ${attachment.name}?`,
      description: "It goes from the Entry now. The earlier version keeps it in History, to save it from there.",
      confirmLabel: "Remove",
      danger: true,
      onConfirm: async () => {
        try {
          await applyNow(() => api.removeAttachment(entry.vault, entry.id, attachment.index));
          setPreviewing(null);
          toast(<>Removed {attachment.name}<span className="subtle"> · the earlier version keeps it in History</span></>, { icon: Trash2 });
        } catch (error) {
          toast(errorMessage(error), { icon: "error" });
        }
      },
    });
  };
  const unstage = (file: StagedFile) => {
    onStaged(staged.filter((candidate) => candidate.id !== file.id));
    void api.discardStaged([file.id]).catch(() => {});
  };
  const save = async (attachment: AttachmentView) => {
    if (!entry) return;
    try {
      const path = await api.saveAttachment(entry.vault, entry.id, attachment.index);
      if (path) toast(`Saved ${attachment.name} to ${path}.`);
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  return (
    <div {...drop.props} className={cn("ee-sec ee-drop", drop.over && "is-drop")} aria-label="Attachments">
      <div className="ee-sec-head">
        <h3>Attachments</h3>
        <span className="n">{attachments.length + staged.length}</span>
        <Button variant="ghost" size="sm" title={entry ? "Attach files" : "Attach files once the Entry is created"} onClick={() => void add()}>
          <Plus /> File
        </Button>
      </div>
      {staged.map((file) => (
        <div key={file.id} className="ee-att">
          <span className="ee-att-ic">
            <Paperclip />
          </span>
          <span className="nm truncate">{file.name}</span>
          <span className="sz">{formatSize(file.size)} · attached on Create</span>
          <span className="ee-att-acts">
            <IconButton size="sm" label={`Don't attach ${file.name}`} onClick={() => unstage(file)}>
              <X />
            </IconButton>
          </span>
        </div>
      ))}
      {drop.over ? (
        <div className="ee-empty ee-drop-hint">Drop the files to attach them{entry ? "" : " once the Entry is created"}.</div>
      ) : attachments.length === 0 ? (
        staged.length === 0 && <div className="ee-empty">No attachments. Drop files here to attach them.</div>
      ) : (
        attachments.map((attachment) => {
          const Icon = fileIcon(attachment);
          const open = previewing === attachment.index;
          return (
            <div key={`${attachment.index}:${attachment.name}`}>
              <div className="ee-att">
                <span className="ee-att-ic">
                  <Icon />
                </span>
                <span className="nm truncate">{attachment.name}</span>
                <span className="sz">{formatSize(attachment.size)}</span>
                <span className="ee-att-acts">
                  {attachment.preview !== "none" && (
                    <Button variant="ghost" size="sm" aria-expanded={open} onClick={() => setPreviewing(open ? null : attachment.index)}>
                      {open ? "Hide preview" : "Preview"}
                    </Button>
                  )}
                  <Button variant="ghost" size="sm" onClick={() => void save(attachment)}>
                    Save…
                  </Button>
                  <Button variant="dangerGhost" size="sm" onClick={() => remove(attachment)}>
                    Remove
                  </Button>
                </span>
              </div>
              {open && entry && <Preview entry={entry} attachment={attachment} />}
            </div>
          );
        })
      )}
    </div>
  );
}

function Preview({ entry, attachment }: { entry: EntryDetail; attachment: AttachmentView }) {
  const preview = useQuery({
    queryKey: ["attachmentPreview", entry.vault, entry.id, attachment.index, attachment.name],
    queryFn: () => api.previewAttachment(entry.vault, entry.id, attachment.index),
    staleTime: 0,
    gcTime: 0,
  });
  const content = preview.data;
  if (preview.error) return <div className="ee-att-prev text-danger">{errorMessage(preview.error)}</div>;
  if (!content) return null;
  return (
    <div className="ee-att-prev">
      {content.kind === "text" ? (
        <>
          {content.text}
          {content.cut && <span className="cut">Only the start is shown.</span>}
        </>
      ) : content.kind === "image" ? (
        <img src={content.dataUrl} alt={attachment.name} />
      ) : (
        <span className="cut">keefast can't show this file. Save it to open it.</span>
      )}
    </div>
  );
}
