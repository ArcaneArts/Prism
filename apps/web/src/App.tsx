import { Suspense, useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { Capacitor } from "@capacitor/core";
import { useQueryClient } from "@tanstack/react-query";
import type { MediaItemSummaryDto, WatchPartyRoomDto } from "@prism/api-client";
import { ChevronLeft, Search } from "lucide-react";
import { BarBlur, IconButton, PageActionsSlot, PageScrollbar, Toaster, cn, useScrolled } from "@prism/ui";
import { ListenTab, MINI_BAR_HEIGHT, MiniPlayer } from "./features/listen";
import { ReadTab } from "./features/read";
import { BottomTabBar, DesktopSidebar, ModeSwitcher } from "./components/Navigation";
import { WatchTab } from "./components/WatchTab";
import { useAudioStore } from "./lib/audioStore";
import { EffectsProvider } from "./effects";
import { AuthScreen } from "./features/auth";
import { DetailPage } from "./features/detail";
import { goBack, useDetailStore } from "./lib/detailStore";
import { pageTransition, setPageContent } from "./lib/pageTransition";
import { PlayersDialog, ProfileSwitcher } from "./features/profiles";
import { SearchDialog } from "./features/search";
import { SettingsTab } from "./features/settings";
import { UploadQueueProvider } from "./features/import";
import { FirstRunSetup, useFirstRunSetup } from "./features/setup";
import { LinkDeviceDialog, isTvMode, readInitialLinkParams } from "./features/tv";
import { MODES, accentFor, applyAccent, resolveTarget, useMediaQuery, useNavigation, type Mode } from "./lib/navigation";
import { prefetchMediaHomes, queryKeys, useRestrictions } from "./lib/queries";
import { applyServerEvent, catchUp, dispatchReconnected, dispatchServerEvent } from "./lib/serverEvents";
import { replayAnnotations } from "./lib/annotationSync";
import { connectionBack, connectionLost, useConnection } from "./lib/connection";
import { forgetDownloads, keepPlaces } from "./lib/downloads";
import { lastKnownProfile, rememberProgressProfile, replayProgress } from "./lib/progressSync";
import { launchOwner, reopenAt, type LaunchState } from "./lib/launchState";
import { useResumeOnLaunch } from "./lib/resumeOnLaunch";
import { DownloadList, useDownloads } from "./features/offline/Downloads";
import { localDeviceDefaults, localDeviceId, refreshDownloads } from "./features/offline/offline";
import { prismClient, useAuthStore } from "./lib/store";
import { lazyNamed } from "./lib/lazy";

// Loaded on first use: hls.js, pdf.js and the TV and Admin screens stay out of the first paint.
const VideoPlayerModal = lazyNamed(() => import("./components/VideoPlayerModal"), "VideoPlayerModal");
const BookReader = lazyNamed(() => import("./features/read/readers/BookReader"), "BookReader");
const AdminTab = lazyNamed(() => import("./features/admin/AdminTab"), "AdminTab");
const TvApp = lazyNamed(() => import("./features/tv/TvApp"), "TvApp");
const ios = Capacitor.getPlatform() === "ios";

export function App() {
  const qc = useQueryClient();
  const scrolled = useScrolled();
  // Closing a reader flushes its reading session; refresh goals / series / shelves once it lands.
  const closeReader = () => {
    setActiveBook(null);
    const refresh = () => {
      for (const queryKey of [
        queryKeys.readHomeAll(),
        queryKeys.booksAll(),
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
  const { accessToken, user, signOut, workerId } = useAuthStore();
  const [activePlayback, setActivePlayback] = useState<{
    id: string;
    title: string;
    startPositionMs?: number;
    /** Reopened on launch: loads paused. */
    startPaused?: boolean;
    party?: WatchPartyRoomDto | null;
  } | null>(null);
  const [activeBook, setActiveBook] = useState<MediaItemSummaryDto | null>(null);
  const [searchOpen, setSearchOpen] = useState(false);
  const [playersOwner, setPlayersOwner] = useState<string | null>(null);
  const [tvMode] = useState(() => isTvMode());
  const [linkModal, setLinkModal] = useState<{ open: boolean; code: string }>(() => readInitialLinkParams());
  const restrictionsQuery = useRestrictions();
  // A sub-profile (kids / parental) only browses; Settings > Import and Admin belong to the main profile.
  // Without the worker, go by the profile this login was on.
  const onSubProfile = Boolean(restrictionsQuery.data ? restrictionsQuery.data.profile_id : lastKnownProfile());
  const isAdmin = Boolean(user?.is_admin || user?.is_owner);
  const allowedModes: Mode[] = [
    "watch",
    "listen",
    "read",
    "settings",
    ...(!onSubProfile && isAdmin ? (["admin"] as Mode[]) : []),
  ];
  const modes = MODES.filter((entry) => allowedModes.includes(entry.id)).map((entry) =>
    entry.id === "settings" && onSubProfile ? { ...entry, sections: entry.sections.filter((s) => s.id !== "import") } : entry,
  );
  const nav = useNavigation(allowedModes);
  const mode = nav.mode;
  const current = modes.find((entry) => entry.id === mode)!;
  // A section this profile can't open (Settings > Import on a kids profile) falls back to the root.
  const section = current.sections.some((s) => s.id === nav.section) ? nav.section : current.sections[0]!.id;
  const detailStack = useDetailStore((s) => s.stack);
  const detailAccent = useDetailStore((s) => s.accent);
  const { clear: clearDetail } = useDetailStore.getState();
  const detail = detailStack[detailStack.length - 1];
  // Any navigation (sidebar, tabs, mode switch, even the section already showing) returns to its root.
  const navGo = nav.go;
  const where = useRef({ mode, section, detail: false });
  where.current = { mode, section, detail: detailStack.length > 0 };
  // A new section blurs in from below (scrolled to its top); leaving a detail page for the section
  // it covers animates back; going nowhere new does nothing.
  const go = useCallback((m: Mode, s?: string) => {
    setShowDownloads(false);
    const now = where.current;
    const moving = m !== now.mode || (s !== undefined && s !== now.section);
    const update = () => {
      clearDetail(!moving);
      navGo(m, s);
      if (moving) window.scrollTo({ top: 0 });
    };
    if (moving) pageTransition("tab", update);
    else if (now.detail) pageTransition("back", update);
    else update();
  }, [clearDetail, navGo]);
  // Header element (top right) that pages portal their actions into.
  const [actionsEl, setActionsEl] = useState<HTMLDivElement | null>(null);
  const wide = useMediaQuery("(min-width: 768px)");
  const queueLength = useAudioStore((s) => s.queue.length);
  const audioActive = useAudioStore((s) => s.queue[s.currentIndex] != null);
  const playerExpanded = useAudioStore((s) => s.expanded);

  // The other modes' home pages load into the cache once the app settles, so switching to one
  // renders its shelves at once instead of loading them in.
  useEffect(() => {
    if (!accessToken) return;
    const idle = window.requestIdleCallback ?? ((cb: () => void) => window.setTimeout(cb, 1500));
    const cancel = window.cancelIdleCallback ?? window.clearTimeout;
    const handle = idle(() => prefetchMediaHomes(qc), { timeout: 4000 });
    return () => cancel(handle);
  }, [accessToken, qc]);

  // Live updates. The socket reconnects by itself (with a fresh token when needed); switching
  // profile opens a new one so the worker sends that profile's events straight away.
  const hasSession = Boolean(accessToken);
  const activeProfileId = restrictionsQuery.data?.profile_id ?? null;
  const eventsScope = prismClient.profileSignal;
  useEffect(() => {
    if (!hasSession) return;
    return prismClient.connectEvents(
      (evt) => {
        applyServerEvent(qc, evt);
        dispatchServerEvent(evt);
      },
      {
        onClose: connectionLost,
        onOpen: (reconnected) => {
          connectionBack();
          if (!reconnected) return;
          catchUp(qc);
          dispatchReconnected();
          void replayProgress(qc);
          void replayAnnotations();
        },
      },
    );
  }, [hasSession, activeProfileId, eventsScope, qc]);

  // Titles on this device stay playable while the worker is away.
  useEffect(() => keepPlaces(), []);
  const downloads = useDownloads().data ?? [];
  const workerAway = useConnection((state) => state.away);
  const [showDownloads, setShowDownloads] = useState(false);
  useEffect(() => setShowDownloads(workerAway), [workerAway]);
  const offlineHome = showDownloads && downloads.length > 0;
  const wasSignedIn = useRef(hasSession);
  useEffect(() => {
    if (wasSignedIn.current && !hasSession) {
      connectionBack();
      void forgetDownloads().catch(() => undefined);
    }
    wasSignedIn.current = hasSession;
  }, [hasSession]);

  // Progress saved while offline goes out once the worker is reachable: on start (as soon as the
  // session's profile is known), when the browser comes back online, and on reconnect above.
  const profileKnown = restrictionsQuery.isSuccess;
  useEffect(() => {
    if (!hasSession || !profileKnown) return;
    rememberProgressProfile(activeProfileId);
    void replayProgress(qc);
    void replayAnnotations();
    void refreshDownloads()
      .then(() => qc.invalidateQueries({ queryKey: queryKeys.downloads() }))
      .catch(() => undefined);
  }, [hasSession, profileKnown, activeProfileId, eventsScope, qc]);
  // Resume on launch: mode, section, pages, the audio bar and the video or book in front come back
  // for this profile on this device (from the worker on a device with nothing saved).
  const [device] = useState(() => ({ id: localDeviceId(), platform: localDeviceDefaults().platform }));
  const serverUrl = useAuthStore((s) => s.serverUrl);
  // An admin's first visit to a server with no libraries: setup instead of empty pages.
  const setup = useFirstRunSetup({
    serverUrl,
    eligible: hasSession && Boolean(user) && isAdmin && profileKnown && !onSubProfile && !tvMode,
  });
  const restoreView = useCallback((state: LaunchState | null) => {
    if (!state) {
      setActivePlayback(null);
      setActiveBook(null);
      navGo("watch");
      return;
    }
    navGo(state.mode, state.section);
    const open = state.open;
    setActivePlayback(
      open?.kind === "video"
        ? { id: open.itemId, title: open.title, startPositionMs: reopenAt(open.positionMs, open.playing), startPaused: true }
        : null,
    );
    setActiveBook(null);
    if (open?.kind === "book") {
      const scope = prismClient.profileSignal;
      // The reader opens at the book's saved spot: send a page turn still queued here first.
      void replayProgress(qc)
        .catch(() => null)
        .then(async () => {
          if (scope.aborted) return;
          const detail = await prismClient.getItemDetail(open.itemId);
          if (!scope.aborted) setActiveBook((current) => current ?? detail.summary);
        })
        .catch(() => {});
    }
  }, [navGo, qc]);
  useResumeOnLaunch({
    owner: hasSession && profileKnown && user && !tvMode ? launchOwner(serverUrl, user.id, activeProfileId) : null,
    device,
    mode,
    section,
    front: activePlayback && !activePlayback.party
      ? { kind: "video", itemId: activePlayback.id, title: activePlayback.title, startPositionMs: activePlayback.startPositionMs ?? 0 }
      : activeBook
        ? { kind: "book", itemId: activeBook.id, title: activeBook.title }
        : null,
    restoreView,
  });
  useEffect(() => {
    if (!hasSession) return;
    const onOnline = () => {
      void replayProgress(qc);
      void replayAnnotations();
    };
    window.addEventListener("online", onOnline);
    return () => window.removeEventListener("online", onOnline);
  }, [hasSession, qc]);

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

  // A detail page colors the whole window (index.css `prism-detail`).
  useLayoutEffect(() => {
    document.documentElement.classList.toggle("prism-detail", Boolean(detail));
  }, [detail]);

  // Global search shortcuts: Cmd/Ctrl+K anywhere, or `/` outside text inputs (not while a player or reader is open).
  useEffect(() => {
    if (!accessToken || tvMode) return;
    const onKey = (e: KeyboardEvent) => {
      if (activePlayback || activeBook) return;
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        setSearchOpen((prev) => !prev);
        return;
      }
      if (e.key === "/" && !e.metaKey && !e.ctrlKey && !e.altKey) {
        const target = e.target as HTMLElement | null;
        if (target?.closest("input, textarea, select, [contenteditable]")) return;
        if (document.querySelector('[role="dialog"], [role="menu"]')) return;
        e.preventDefault();
        setSearchOpen(true);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [accessToken, tvMode, activePlayback, activeBook]);

  // Escape or the mouse's back button leaves a detail page (not while a player, reader or dialog is open).
  useEffect(() => {
    if (!detail || activePlayback || activeBook) return;
    const covered = () => Boolean(document.querySelector('[role="dialog"], [role="menu"]'));
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && !e.defaultPrevented && !covered()) goBack();
    };
    const onMouse = (e: MouseEvent) => {
      if (e.button === 3 && !covered()) goBack();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("mouseup", onMouse);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("mouseup", onMouse);
    };
  }, [detail, activePlayback, activeBook]);

  const signedIn = Boolean(accessToken && user);
  const currentOwner = signedIn && user ? launchOwner(serverUrl, user.id, activeProfileId) : null;
  useEffect(() => setPlayersOwner(null), [currentOwner]);
  // The player is small next to hls.js and the readers: fetch it while idle so Play (and joining a
  // watch party on a slow link) doesn't wait for it.
  useEffect(() => {
    if (!signedIn) return;
    const idle = window.requestIdleCallback ?? ((cb: () => void) => window.setTimeout(cb, 1500));
    const cancel = window.cancelIdleCallback ?? window.clearTimeout;
    const handle = idle(() => VideoPlayerModal.preload());
    return () => cancel(handle);
  }, [signedIn]);
  // Each mode tints the whole app (buttons, progress bars, highlights); a detail page tints it
  // with its artwork instead. First-run setup, like sign-in, is in Prism's own violet.
  const activeAccent = !signedIn
    ? null
    : setup.open
      ? accentFor("settings")
      : detail && detailAccent
        ? { ...accentFor(mode), ...detailAccent }
        : accentFor(mode);
  useEffect(() => {
    applyAccent(activeAccent);
  }, [activeAccent]);

  if (tvMode) {
    return (
      <Suspense fallback={null}>
        <TvApp />
      </Suspense>
    );
  }

  if (!accessToken || !user) {
    return (
      <EffectsProvider paused={false}>
        <AuthScreen />
      </EffectsProvider>
    );
  }

  if (setup.open) {
    return (
      <EffectsProvider paused={false}>
        <FirstRunSetup
          onDone={() => {
            setup.finish();
            go("watch");
          }}
        />
        <Toaster />
      </EffectsProvider>
    );
  }

  const accountControls = (
    <ProfileSwitcher
      user={user}
      variant={wide ? "row" : "avatar"}
      onOpenSettings={() => go("settings", "general")}
      onOpenPlayers={() => setPlayersOwner(currentOwner)}
      onSwitched={() => {
        setActivePlayback(null);
        setActiveBook(null);
        setSearchOpen(false);
        go("watch");
      }}
      onSignOut={signOut}
    />
  );
  const sectionLabel = current.sections.find((s) => s.id === section)?.label ?? current.label;
  const below = detailStack[detailStack.length - 2];
  const backLabel = !below
    ? sectionLabel
    : below.kind === "item"
      ? (below.seed?.item_kind === "episode" || below.seed?.item_kind === "track" ? "Back" : (below.seed?.title ?? "Back"))
      : "name" in below
        ? below.name
        : "Back";
  const sectionNav = {
    mode: current,
    active: section,
    onSelect: (id: string) => go(mode, id),
    badges: mode === "listen" ? { queue: queueLength } : undefined,
  };

  return (
    <EffectsProvider paused={Boolean(activePlayback || activeBook)} accentHex={activeAccent?.color}>
    <div className={cn(
      "flex min-h-screen flex-col text-foreground md:pl-48 md:[--sidebar-w:12rem]",
      detail ? "bg-transparent" : "bg-background",
      // Reserve the same space as the sticky header when it's pinned through iOS rubber-banding.
      ios && "pt-[calc(var(--app-inset-top)+--spacing(14))]",
    )}>
      {/*
        Transparent and above the page and the header: a detail page's hero art and the header's
        blur both run on under it, so nothing draws a seam where the sidebar meets the content. Also
        above the mini player's edge blur (z-41), so its footer stays sharp, except while the player
        is expanded and grows up over it.
      */}
      {wide && <aside className={cn("fixed left-0 top-0 flex w-48 flex-col", playerExpanded ? "z-40" : "z-[41]")} style={{ bottom: audioActive ? MINI_BAR_HEIGHT : 0 }}>
        <DesktopSidebar {...sectionNav} modes={modes} onMode={(entry) => go(entry.id, entry.sections[0]!.id)} />
        <div className="flex shrink-0 items-center px-3 py-2">{accountControls}</div>
      </aside>}
      <header className={cn("top-0 z-30 pt-[var(--app-inset-top)]", ios ? "fixed inset-x-0 md:left-[var(--sidebar-w)]" : "sticky")}>
        {/* On iOS, artwork sits behind the clock and controls even at rest. Fade below both. */}
        <BarBlur
          overhang={scrolled || (ios && Boolean(detail))}
          tint={detail ? (ios ? "color-mix(in oklab, var(--detail-bg) 68%, transparent)" : "transparent") : undefined}
          className="md:-left-[var(--sidebar-w)]"
        />
        <div className={cn("mx-auto flex h-14 items-center gap-3 px-3 md:px-6", !detail && "max-w-7xl")}>
          {detail ? (
            <button
              type="button"
              onClick={goBack}
              className="-ml-1.5 flex min-w-0 items-center gap-0.5 rounded-full py-1.5 pl-1 pr-3 text-sm font-medium transition hover:bg-[color-mix(in_oklab,var(--color-foreground)_12%,transparent)]"
              data-testid="detail-back"
            >
              <ChevronLeft className="size-5 shrink-0" />
              <span className="truncate">{backLabel}</span>
            </button>
          ) : wide ? (
            // The sidebar already says which mode; the header names the page, lined up with it.
            <h1 className="min-w-0 truncate text-xl font-semibold tracking-tight" data-testid="page-title">
              {offlineHome ? "Downloads" : sectionLabel}
            </h1>
          ) : (
            <ModeSwitcher modes={modes} current={current} onSelect={(m) => go(m)} />
          )}
          <div className="min-w-0 flex-1" />
          <div className="flex items-center gap-1 shrink-0">
            <div ref={setActionsEl} className={cn("flex items-center gap-1.5 empty:hidden mr-1", detail && "hidden")} data-testid="page-actions" />
            {wide ? (
              <button
                type="button"
                onClick={() => setSearchOpen(true)}
                className="flex items-center gap-2 rounded-lg px-2.5 py-1.5 text-sm text-muted-foreground transition hover:bg-muted hover:text-foreground"
                aria-label="Search library"
                data-testid="global-search-btn"
              >
                <Search className="h-4 w-4" />
                <span>Search</span>
                <kbd className="rounded bg-muted px-1.5 py-0.5 text-[10px] font-medium text-muted-foreground">⌘K</kbd>
              </button>
            ) : (
              <IconButton
                icon={Search}
                label="Search library"
                onClick={() => setSearchOpen(true)}
                data-testid="global-search-btn"
              />
            )}
            {!wide && accountControls}
          </div>
        </div>
      </header>

      <UploadQueueProvider
        key={`${workerId}:${launchOwner(serverUrl, user.id, restrictionsQuery.data ? activeProfileId : "pending")}`}
        ready={Boolean(restrictionsQuery.data)}
      >
      <PageActionsSlot.Provider value={actionsEl}>
      <main
        ref={setPageContent}
        className="w-full flex-1"
        style={{ paddingBottom: `calc(var(--prism-bottom-bar, 0px) + ${audioActive ? MINI_BAR_HEIGHT : "0px"} + 1.5rem)` }}
      >
        {offlineHome && (
          <div className="mx-auto w-full max-w-7xl space-y-6 px-3 pt-4 md:px-6 md:pt-6" data-testid="offline-home">
            <p className="text-sm text-muted-foreground" role="status">
              Can't reach your worker. These titles play from this device. Prism reconnects by itself.
            </p>
            <DownloadList downloads={downloads} onPlayVideo={setActivePlayback} onOpenBook={setActiveBook} />
          </div>
        )}
        {detail && !offlineHome && (
          // A detail page takes the whole content column; the section under it stays mounted (hidden)
          // so going back finds it as it was.
          <div key={detailStack.length}>
            <DetailPage route={detail} onPlayVideo={setActivePlayback} />
          </div>
        )}
        <div className={cn("mx-auto w-full max-w-7xl px-3 pt-4 md:px-6 md:pt-6", (detail || offlineHome) && "hidden")}>
        {mode === "watch" && (
          <WatchTab section={section} onPlayItem={setActivePlayback} />
        )}
        {mode === "listen" && <ListenTab section={section} />}
        {mode === "read" && <ReadTab section={section} onOpenBook={setActiveBook} />}
        {mode === "settings" && <SettingsTab section={section} user={user} onPlayItem={setActivePlayback} onOpenBook={setActiveBook} />}
        {mode === "admin" && (
          <Suspense fallback={null}>
            <AdminTab section={section} />
          </Suspense>
        )}
        </div>
      </main>
      </PageActionsSlot.Provider>
      </UploadQueueProvider>

      {!wide && <BottomTabBar {...sectionNav} blur={!audioActive} tint={detail ? "transparent" : undefined} />}

      <Suspense fallback={null}>
        {activePlayback && (
          <VideoPlayerModal
            key={`${activePlayback.id}:${activePlayback.party?.id ?? "solo"}`}
            itemId={activePlayback.id}
            title={activePlayback.title}
            startPositionMs={activePlayback.startPositionMs}
            startPaused={activePlayback.startPaused}
            party={activePlayback.party ?? null}
            onPlayNext={(next) => setActivePlayback(next)}
            onClose={() => setActivePlayback(null)}
          />
        )}

        {activeBook && <BookReader book={activeBook} onClose={closeReader} />}
      </Suspense>
      <SearchDialog
        key={profileKnown ? currentOwner : null}
        open={searchOpen}
        onClose={() => setSearchOpen(false)}
        onPlayVideo={setActivePlayback}
        onOpenBook={setActiveBook}
      />
      {linkModal.open && (
        <LinkDeviceDialog initialCode={linkModal.code} onClose={() => setLinkModal({ open: false, code: "" })} />
      )}
      {playersOwner && playersOwner === currentOwner && (
        <PlayersDialog owner={playersOwner} onClose={() => {
          setPlayersOwner(null);
          document.querySelector<HTMLElement>('[data-testid="profile-switcher-btn"]')?.focus();
        }} />
      )}

      <PageScrollbar bottom={`calc(var(--prism-bottom-bar, 0px) + ${audioActive ? MINI_BAR_HEIGHT : "0px"})`} />
      <MiniPlayer videoActive={Boolean(activePlayback)} />
      <Toaster />
    </div>
    </EffectsProvider>
  );
}
