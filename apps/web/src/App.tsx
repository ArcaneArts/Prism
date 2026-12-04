import { useEffect, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import {
  BookOpen,
  Film,
  Headphones,
  Inbox,
  LogOut,
  Settings,
  Upload,
} from "lucide-react";
import type { MediaItemSummaryDto, WatchPartyRoomDto } from "@prism/api-client";
import { Badge, Button } from "@prism/ui";
import { AdminTab } from "./components/AdminTab";
import { AuthScreen } from "./components/AuthScreen";
import { EpubReaderModal } from "./components/EpubReaderModal";
import { ImportAllTab } from "./components/ImportAllTab";
import { ListenTab } from "./components/ListenTab";
import { MiniPlayer } from "./components/MiniPlayer";
import { PdfReaderModal } from "./components/PdfReaderModal";
import { PendingTab } from "./components/PendingTab";
import { ProfileSwitcher, useRestrictions } from "./components/ProfileSwitcher";
import { ReadTab } from "./components/ReadTab";
import { VideoPlayerModal } from "./components/VideoPlayerModal";
import { WatchTab } from "./components/WatchTab";
import { prismClient, useAuthStore } from "./lib/store";

type NavTab = "watch" | "listen" | "read" | "pending" | "import" | "admin";

export function App() {
  const qc = useQueryClient();
  // Closing a reader flushes its reading session; refresh goals / series / shelves once it lands.
  const closeReader = () => {
    setActiveBook(null);
    const refresh = () => {
      for (const key of ["read-home", "reading-goals", "series-progress", "bookshelf"]) {
        void qc.invalidateQueries({ queryKey: [key] });
      }
    };
    refresh();
    window.setTimeout(refresh, 800);
  };
  const { accessToken, user, clearAuth } = useAuthStore();
  const [tab, setTab] = useState<NavTab>("watch");
  const [activePlayback, setActivePlayback] = useState<{
    id: string;
    title: string;
    startPositionMs?: number;
    party?: WatchPartyRoomDto | null;
  } | null>(null);
  const [activeBook, setActiveBook] = useState<MediaItemSummaryDto | null>(null);
  const restrictionsQuery = useRestrictions();
  // A sub-profile (kids / parental) only browses; management tabs belong to the main profile.
  const onSubProfile = Boolean(restrictionsQuery.data?.profile_id);

  useEffect(() => {
    if (!accessToken) return;
    const disconnect = prismClient.connectEvents((evt) => {
      if (
        evt.type === "item_identified" ||
        evt.type === "source_file_discovered" ||
        evt.type === "scan_progress"
      ) {
        void qc.invalidateQueries({ queryKey: ["watch-home"] });
        void qc.invalidateQueries({ queryKey: ["listen-home"] });
        void qc.invalidateQueries({ queryKey: ["read-home"] });
        void qc.invalidateQueries({ queryKey: ["pending"] });
      }
      if (evt.type === "progress_synced") {
        void qc.invalidateQueries({ queryKey: ["watch-home"] });
        void qc.invalidateQueries({ queryKey: ["listen-home"] });
        void qc.invalidateQueries({ queryKey: ["read-home"] });
      }
    });
    return disconnect;
  }, [accessToken, qc]);

  // The desktop app's tray menu opens the GUI on a tab ("Worker Admin…", "Pending Files…").
  useEffect(() => {
    const tabs: NavTab[] = ["watch", "listen", "read", "pending", "import", "admin"];
    const onNavigate = (e: Event) => {
      const next = (e as CustomEvent<string>).detail as NavTab;
      if (tabs.includes(next)) setTab(next);
    };
    window.addEventListener("prism:navigate", onNavigate);
    return () => window.removeEventListener("prism:navigate", onNavigate);
  }, []);

  if (!accessToken || !user) {
    return <AuthScreen />;
  }

  const navItems: {
    id: NavTab;
    label: string;
    icon: typeof Film;
    badge?: string;
    adminOnly?: boolean;
    mainProfileOnly?: boolean;
  }[] = [
    { id: "watch", label: "Watch", icon: Film },
    { id: "listen", label: "Listen", icon: Headphones },
    { id: "read", label: "Read", icon: BookOpen },
    { id: "pending", label: "Pending", icon: Inbox, mainProfileOnly: true },
    { id: "import", label: "Import All", icon: Upload, mainProfileOnly: true },
    { id: "admin", label: "Admin", icon: Settings, adminOnly: true, mainProfileOnly: true },
  ];

  return (
    <div className="min-h-screen bg-background text-foreground flex flex-col">
      <header className="sticky top-0 z-20 border-b border-border bg-background/85 backdrop-blur">
        <div className="mx-auto flex h-14 max-w-7xl items-center justify-between px-4 gap-3">
          <div className="flex items-center gap-5 overflow-x-auto">
            <span className="text-lg font-bold tracking-tight bg-gradient-to-r from-violet-400 to-cyan-400 bg-clip-text text-transparent shrink-0">
              PRISM
            </span>
            <nav className="flex items-center gap-1">
              {navItems
                .filter((i) => !i.adminOnly || user.is_admin || user.is_owner)
                .filter((i) => !i.mainProfileOnly || !onSubProfile)
                .map((item) => {
                  const Icon = item.icon;
                  const active = tab === item.id;
                  return (
                    <Button
                      key={item.id}
                      variant={active ? "secondary" : "ghost"}
                      size="sm"
                      onClick={() => setTab(item.id)}
                      data-testid={`nav-${item.id}`}
                    >
                      <Icon className="h-4 w-4" />
                      <span>{item.label}</span>
                      {item.badge && <Badge variant="outline">{item.badge}</Badge>}
                    </Button>
                  );
                })}
            </nav>
          </div>
          <div className="flex items-center gap-2 shrink-0">
            <ProfileSwitcher
              displayName={user.display_name}
              onSwitched={() => {
                setActivePlayback(null);
                setActiveBook(null);
                setTab("watch");
              }}
            />
            <Button
              variant="ghost"
              size="icon"
              title="Sign Out"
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

      <main className="mx-auto w-full max-w-7xl flex-1 p-6">
        {tab === "watch" && (
          <WatchTab
            onPlayItem={setActivePlayback}
            onGoPending={() => setTab("pending")}
          />
        )}
        {tab === "listen" && <ListenTab onGoPending={() => setTab("pending")} />}
        {tab === "read" && (
          <ReadTab
            onOpenBook={setActiveBook}
            onGoPending={() => setTab("pending")}
          />
        )}
        {tab === "pending" && !onSubProfile && <PendingTab onPlayItem={setActivePlayback} />}
        {tab === "import" && !onSubProfile && <ImportAllTab />}
        {tab === "admin" && !onSubProfile && (user.is_admin || user.is_owner) && <AdminTab />}
      </main>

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
    </div>
  );
}
