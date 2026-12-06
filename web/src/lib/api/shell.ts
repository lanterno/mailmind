// The shell the page runs in, as GET /api/shell answers it: `desktop`, a person's own machine, or `webmail`, an install
// signed in to through its mail server, with who is signed in and what the page may offer there. It never changes while
// the page is open, so it is read once.
import { useQuery } from "@tanstack/react-query";
import { get } from "./client";
import type { GetAnswers } from "./types";

export type Shell = GetAnswers["/api/shell"];

export const shellQuery = { queryKey: ["shell"], queryFn: () => get("/api/shell"), staleTime: Infinity, gcTime: Infinity };

// The shell, once it has come: undefined until then, and if it couldn't be read.
export function useShell(): Shell | undefined {
  return useQuery(shellQuery).data;
}

// Whether the page runs in the webmail.
export const inWebmail = (shell: Shell | undefined) => shell?.shell === "webmail";
