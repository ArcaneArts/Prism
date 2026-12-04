import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { LogOut } from "lucide-react";
import type { MediaItemSummaryDto, WatchPartyRoomDto } from "@prism/api-client";
import { Button, PageActionsSlot, ProgressiveBlur, Toaster, useScrolled } from "@prism/ui";
import { AdminTab } from "./components/AdminTab";
import { AuthScreen } from "./components/AuthScreen";
import { EpubReaderModal } from "./components/EpubReaderModal";
import { ImportAllTab } from "./components/ImportAllTab";
import { ListenTab } from "./components/ListenTab";
import { MiniPlayer } from "./components/MiniPlayer";
import { BottomTabBar, ModeSwitcher, SectionTabs } from "./components/Navigation";
import { PdfReaderModal } from "./components/PdfReaderModal";
import { PendingTab } from "./components/PendingTab";
import { ProfileSwitcher } from "./components/ProfileSwitcher";
import { ReadTab } from "./components/ReadTab";
import { VideoPlayerModal } from "./components/VideoPlayerModal";
import { WatchTab } from "./components/WatchTab";
import { useAudioStore } from "./lib/audioStore";
import { EffectsProvider } from "./effects";
import { MODES, accentFor, applyAccent, modeDef, resolveTarget, useMediaQuery, useNavigation, type Mode } from "./lib/navigation";
import { invalidateMediaHomes, queryKeys, useRestrictions } from "./lib/queries";
import { prismClient, useAuthStore } from "./lib/store";

export function App() {
  const qc = useQueryClient();
  const scrolled = useScrolled();
  // Closing a reader flushes its reading session; refresh goals / series / shelves once it lands.
  const closeReader = () => {
    setActiveBook(null);
    const refresh = () => {
      for (const queryKey of [
        queryKeys.readHomeAll(),
        queryKeys.readingGoals(),
        queryKeys.seriesProgress(),
        queryKeys.bookshelfAll(),
      ]) {
        void qc.invalidateQueries({ queryKey });
      }
    };
    refresh();
    window.setTimeout(refresh, 800);
  };
  const { accessToken, user, clearAuth } = useAuthStore();
  const [activePlayback, setActivePlayback] = useState<{
    id: string;
    title: string;
    startPositionMs?: number;
    party?: WatchPartyRoomDto | null;
  } | null>(null);
  const [activeBook, setActiveBook] = useState<MediaItemSummaryDto | null>(null);
  const restrictionsQuery = useRestrictions();
  // A sub-profile (kids / parental) only browses; Import and Admin belong to the main profile.
  const onSubProfile = Boolean(restrictionsQuery.data?.profile_id);
  const isAdmin = Boolean(user?.is_admin || user?.is_owner);
  const allowedModes: Mode[] = [
    "watch",
    "listen",
    "read",
    ...(onSubProfile ? [] : (["import"] as Mode[])),
    ...(!onSubProfile && isAdmin ? (["admin"] as Mode[]) : []),
  ];
  const { mode, section, go } = useNavigation(allowedModes);
  // Header element (top right) that pages portal their actions into.
  const [actionsEl, setActionsEl] = useState<HTMLDivElement | null>(null);
  const wide = useMediaQuery("(min-width: 768px)");
  const queueLength = useAudioStore((s) => s.queue.length);

  useEffect(() => {
    if (!accessToken) return;
    const disconnect = prismClient.connectEvents((evt) => {
      if (
        evt.type === "item_identified" ||
        evt.type === "source_file_discovered" ||
        evt.type === "scan_progress"
      ) {
        void invalidateMediaHomes(qc, true);
      }
      if (evt.type === "progress_synced") {
        void invalidateMediaHomes(qc, false);
      }
    });
    return disconnect;
  }, [accessToken, qc]);

  // The desktop app's tray menu opens the GUI on a page ("Worker Admin…", "Pending Files…").
  useEffect(() => {
    const onNavigate = (e: Event) => {
      const target = resolveTarget((e as CustomEvent<string>).detail);
      if (target) go(...target);
    };
    window.addEventListener("prism:navigate", onNavigate);
    return () => window.removeEventListener("prism:navigate", onNavigate);
  }, [go]);

  // Phones get a bottom tab bar; the mini player and page content sit above it.
  useEffect(() => {
    document.documentElement.style.setProperty(
      "--prism-bottom-bar",
      wide ? "0px" : "calc(3.5rem + env(safe-area-inset-bottom))",
    );
  }, [wide]);

  // Each mode/section tints the whole app (buttons, progress bars, highlights).
  const signedIn = Boolean(accessToken && user);
  const activeAccent = signedIn ? accentFor(mode, section) : null;
  useEffect(() => {
    applyAccent(activeAccent);
  }, [activeAccent]);

  if (!accessToken || !user) {
    return (
      <EffectsProvider paused={false}>
        <AuthScreen />
      </EffectsProvider>
    );
  }

  const current = modeDef(mode);
  const goPending = onSubProfile ? undefined : () => go("import", "pending");
  const sectionNav = {
    mode: current,
    active: section,
    onSelect: (id: string) => go(mode, id),
    badges: mode === "listen" ? { queue: queueLength } : undefined,
  };

  return (
    <EffectsProvider paused={Boolean(activePlayback || activeBook)} accentHex={activeAccent?.color}>
    <div className="min-h-screen bg-background text-foreground flex flex-col">
      <header className="sticky top-0 z-30 pt-[var(--app-inset-top)]">
        {/*
          The bar's material: full blur behind the bar, its radius thinning out over 3rem below it.
          The tail only reaches past the bar once content scrolls under it; at the top it stays
          inside the bar, so nothing below the bar is blurred at rest.
        */}
        <ProgressiveBlur
          className="absolute inset-x-0 top-0 -z-10 transition-[height] duration-300 ease-out"
          style={{ height: scrolled ? "calc(100% + 3rem)" : "100%" }}
          fade="3rem"
          maxBlur={16}
          tint="color-mix(in oklab, var(--color-background) 85%, transparent)"
        />
        <div className="mx-auto flex h-14 max-w-7xl items-center gap-3 px-3 md:px-4">
          <ModeSwitcher
            modes={MODES.filter((m) => allowedModes.includes(m.id))}
            current={current}
            onSelect={(m) => go(m)}
          />
          <div className="min-w-0 flex-1">{wide && <SectionTabs {...sectionNav} />}</div>
          <div className="flex items-center gap-1 shrink-0">
            <div ref={setActionsEl} className="flex items-center gap-1.5 empty:hidden mr-1" data-testid="page-actions" />
            <ProfileSwitcher
              displayName={user.display_name}
              onSwitched={() => {
                setActivePlayback(null);
                setActiveBook(null);
                go("watch");
              }}
            />
            <Button
              variant="ghost"
              size="icon"
              title="Sign out"
              onClick={async () => {
                try {
                  await prismClient.logout();
                } catch {
                  // ignore
                }
                clearAuth();
              }}
            >
              <LogOut className="h-4 w-4" />
            </Button>
          </div>
        </div>
      </header>

      <PageActionsSlot.Provider value={actionsEl}>
      <main
        className="mx-auto w-full max-w-7xl flex-1 px-3 py-4 md:p-6"
        style={{ paddingBottom: "calc(var(--prism-bottom-bar, 0px) + 1.5rem)" }}
      >
        {mode === "watch" && (
          <WatchTab section={section} onPlayItem={setActivePlayback} onGoPending={goPending} />
        )}
        {mode === "listen" && <ListenTab section={section} onGoPending={goPending} />}
        {mode === "read" && <ReadTab section={section} onOpenBook={setActiveBook} onGoPending={goPending} />}
        {mode === "import" && section === "pending" && <PendingTab onPlayItem={setActivePlayback} />}
        {mode === "import" && section === "upload" && <ImportAllTab />}
        {mode === "admin" && <AdminTab section={section} onSection={(s) => go("admin", s)} />}
      </main>
      </PageActionsSlot.Provider>

      {!wide && <BottomTabBar {...sectionNav} />}

      {activePlayback && (
        <VideoPlayerModal
          key={`${activePlayback.id}:${activePlayback.party?.id ?? "solo"}`}
          itemId={activePlayback.id}
          title={activePlayback.title}
          startPositionMs={activePlayback.startPositionMs}
          party={activePlayback.party ?? null}
          onClose={() => setActivePlayback(null)}
        />
      )}

      {activeBook &&
        ((activeBook.ebook_format ?? "epub").toLowerCase() === "pdf" ? (
          <PdfReaderModal book={activeBook} onClose={closeReader} />
        ) : (
          <EpubReaderModal book={activeBook} onClose={closeReader} />
        ))}

      <MiniPlayer />
      <Toaster />
    </div>
    </EffectsProvider>
  );
}
