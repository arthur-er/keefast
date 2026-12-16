// Shows keefast's icon in the sign-in fields of every page, once the user turns it on in the
// popup (ADR 0007): the service worker registers this script then. It reads no Entries: the
// icon asks the service worker when clicked. It runs in pages' frames too, where it shows the
// icon in sign-in, 2FA and payment fields, as sites sign in through frames of their own and
// payment providers often put their fields in frames (ADR 0010); the command palette opens over
// the page, never in a frame. And it tells the extension the logins the user submits, in the
// page and its frames, as the page script does once the user fills a page: nothing until they
// submit.
import { browser } from "wxt/browser";
import { defineUnlistedScript } from "wxt/utils/define-unlisted-script";
import { watchSubmissionsOnce } from "../capture";
import { FieldIcons } from "../field-icons";
import type { PageAnswers, PageMessage, TabMessage } from "../messages";
import { hostPalette } from "../palette-host";
import { watchContextTarget, watchFocusTarget } from "../target-fill";

declare global {
  // In the extension's isolated world: the page's own scripts can't see it.
  var keefastFields: FieldIcons | "starting" | undefined;
}

function ask<M extends PageMessage>(message: M): Promise<PageAnswers[M["type"]]> {
  return browser.runtime.sendMessage(message);
}

/**
 * Whether the user just did this: the page's own scripts can submit forms and send events
 * too, to get a password of their choosing offered as an Entry's.
 */
function byUser(event: Event): boolean {
  return event.isTrusted && navigator.userActivation.isActive;
}

export default defineUnlistedScript(async () => {
  if (globalThis.keefastFields) return;
  if (location.protocol !== "https:" && location.protocol !== "http:") return;
  globalThis.keefastFields = "starting";
  // The user may have hidden keefast on the site.
  const start = await ask({ type: "fields-start" }).catch(() => undefined);
  if (start?.show !== true) {
    if (globalThis.keefastFields === "starting") globalThis.keefastFields = undefined;
    return;
  }
  if (globalThis.keefastFields !== "starting") return;
  const inFrame = window !== window.top;
  const icons = new FieldIcons(
    document,
    {
      click: (field, choose) => ask({ type: "field-click", field, choose }),
      async connect() {
        const answer = await ask({ type: "connect" });
        return answer.ok ? { ok: true } : answer;
      },
      async openApp() {
        const answer = await ask({ type: "open-app" });
        return answer.ok ? { ok: true } : answer;
      },
    },
    { inFrame, onlyOnFocus: start.onlyOnFocus },
  );
  globalThis.keefastFields = icons;
  icons.start();
  // The service worker says when keefast unlocks, to this frame only if its tooltip said locked.
  browser.runtime.onMessage.addListener((message: TabMessage) => {
    if (message?.type === "retry-field" && globalThis.keefastFields === icons) icons.retryLocked();
  });
  // Hiding keefast on the site stops this too.
  const stopWatching = watchSubmissionsOnce(
    window,
    (submission) => void browser.runtime.sendMessage(submission).catch(() => {}),
    byUser,
  );
  watchFocusTarget(document);
  if (!inFrame) watchContextTarget(document);
  const hide = () => {
    icons.stop();
    stopWatching();
    if (globalThis.keefastFields === icons) globalThis.keefastFields = undefined;
  };
  if (inFrame) {
    // Hiding keefast on the site hides it in the site's frames too.
    const onMessage = (message: TabMessage) => {
      if (message?.type === "hide-fields") {
        browser.runtime.onMessage.removeListener(onMessage);
        hide();
      }
    };
    browser.runtime.onMessage.addListener(onMessage);
  } else {
    hostPalette(hide);
  }
});
