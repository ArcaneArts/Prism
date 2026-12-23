export interface UploadSelection {
  file: File;
  relativePath: string;
}

// A missed drop must not navigate away from a running upload or player.
export function preventFileNavigation(event: DragEvent) {
  if (event.defaultPrevented || !event.dataTransfer?.types.includes("Files")) return;
  if (event.target instanceof HTMLInputElement && event.target.type === "file") return;
  event.preventDefault();
  event.dataTransfer.dropEffect = "none";
}

export function pickedFiles(files: FileList): UploadSelection[] {
  return Array.from(files)
    .filter(file => !file.webkitRelativePath?.split("/").some(part => part.startsWith(".")))
    .map(file => ({ file, relativePath: (file.webkitRelativePath || file.name).replace(/^\/+/, "") }));
}

/** Capture entries during the drop event. The browser clears the transfer before
 * the first directory read returns. Keep the batch local until the walk finishes. */
export async function droppedFiles(data: DataTransfer, signal: AbortSignal): Promise<UploadSelection[]> {
  const roots = Array.from(data.items)
    .filter(item => item.kind === "file")
    .map(item => item.webkitGetAsEntry?.() ?? item.getAsFile());
  if (!roots.length) return pickedFiles(data.files);

  const files: UploadSelection[] = [];
  async function collect(entry: FileSystemEntry, parent: string) {
    signal.throwIfAborted();
    if ((parent || entry.isDirectory) && entry.name.startsWith(".")) return;
    const relativePath = parent + entry.name;
    if (entry.isFile) {
      const file = await new Promise<File>((resolve, reject) => (entry as FileSystemFileEntry).file(resolve, reject));
      files.push({ file, relativePath });
      return;
    }
    const reader = (entry as FileSystemDirectoryEntry).createReader();
    for (;;) {
      signal.throwIfAborted();
      const batch = await new Promise<FileSystemEntry[]>((resolve, reject) => reader.readEntries(resolve, reject));
      if (!batch.length) return;
      for (const child of batch) await collect(child, relativePath + "/");
    }
  }

  for (const root of roots) {
    if (!root) throw new Error("Unreadable drop");
    if (root instanceof File) files.push({ file: root, relativePath: root.name });
    else await collect(root, "");
  }
  signal.throwIfAborted();
  return files;
}
