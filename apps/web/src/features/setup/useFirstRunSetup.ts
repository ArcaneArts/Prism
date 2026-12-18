import { useEffect, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { queryKeys } from "../../lib/queries";
import { prismClient } from "../../lib/store";

const doneKey = (serverUrl: string) => `prism_setup_done:${serverUrl}`;

function setupDone(serverUrl: string): boolean {
  try {
    return localStorage.getItem(doneKey(serverUrl)) !== null;
  } catch {
    return false;
  }
}

/**
 * Whether to show first-run setup: to an admin on the main profile of a server with no libraries,
 * unless setup was finished or put off on this device. Once shown it stays until `finish`, even
 * after the library it adds exists.
 */
export function useFirstRunSetup({ serverUrl, eligible }: { serverUrl: string; eligible: boolean }) {
  // The same query as `useLibraries`, asked only once there's an admin session to ask with.
  const libraries = useQuery({
    queryKey: queryKeys.libraries(),
    queryFn: () => prismClient.getLibraries(),
    enabled: eligible,
  });
  const empty = eligible && libraries.isSuccess && libraries.data.length === 0;
  const [open, setOpen] = useState(false);

  useEffect(() => {
    if (empty && !setupDone(serverUrl)) setOpen(true);
  }, [empty, serverUrl]);
  useEffect(() => {
    if (!eligible) setOpen(false);
  }, [eligible]);

  const finish = () => {
    try {
      localStorage.setItem(doneKey(serverUrl), new Date().toISOString());
    } catch {
      // Storage blocked: it shows again next time the server is empty.
    }
    setOpen(false);
  };
  return { open, finish };
}
