// PDF export: the messages are laid out in #print-root, outside the window
// and shown only in @media print (app.css), then the backend prints the page
// to a file with WebKitGTK. A tall message continues over several pages.
import { mount, unmount } from "svelte";
import { api, type FullMessage } from "./api";
import PrintMessage from "./components/PrintMessage.svelte";

/** Returns the path of the PDF, null if the user cancelled. */
export async function printToPdf(messages: FullMessage[], name: string): Promise<string | null> {
  const root = document.createElement("div");
  root.id = "print-root";
  document.body.append(root);
  const shown: ReturnType<typeof mount>[] = [];
  try {
    // every message laid out with its images (at most 20 seconds in all)
    await Promise.race([
      Promise.all(messages.map((m) => new Promise<void>((onrendered) => shown.push(mount(PrintMessage, { target: root, props: { m, onrendered } }))))),
      new Promise((ok) => setTimeout(ok, 20000)),
    ]);
    return await api.exportPdf(name);
  } finally {
    shown.forEach((c) => unmount(c));
    root.remove();
  }
}
