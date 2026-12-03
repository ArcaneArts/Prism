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
import { Badge, Button, Card, CardContent, CardHeader, CardTitle } from "@prism/ui";
import { AdminTab } from "./components/AdminTab";
import { AuthScreen } from "./components/AuthScreen";
import { ImportAllTab } from "./components/ImportAllTab";
import { PendingTab } from "./components/PendingTab";
import { VideoPlayerModal } from "./components/VideoPlayerModal";
import { WatchTab } from "./components/WatchTab";
import { prismClient, useAuthStore } from "./lib/store";

type NavTab = "watch" | "listen" | "read" | "pending" | "import" | "admin";

export function App() {
  const qc = useQueryClient();
  const { accessToken, user, clearAuth } = useAuthStore();
  const [tab, setTab] = useState<NavTab>("watch");
  const [activePlayback, setActivePlayback] = useState<{
    id: string;
    title: string;
    startPositionMs?: number;
  } | null>(null);

  useEffect(() => {
    if (!accessToken) return;
    const disconnect = prismClient.connectEvents((evt) => {
      if (
        evt.type === "item_identified" ||
        evt.type === "source_file_discovered" ||
        evt.type === "scan_progress"
      ) {
        void qc.invalidateQueries({ queryKey: ["watch-home"] });
        void qc.invalidateQueries({ queryKey: ["pending"] });
      }
      if (evt.type === "progress_synced") {
        void qc.invalidateQueries({ queryKey: ["watch-home"] });
      }
    });
    return disconnect;
  }, [accessToken, qc]);

  if (!accessToken || !user) {
    return <AuthScreen />;
  }

  const navItems: {
    id: NavTab;
    label: string;
    icon: typeof Film;
    badge?: string;
    adminOnly?: boolean;
  }[] = [
    { id: "watch", label: "Watch", icon: Film },
    { id: "listen", label: "Listen", icon: Headphones, badge: "Phase 2" },
    { id: "read", label: "Read", icon: BookOpen, badge: "Phase 2" },
    { id: "pending", label: "Pending", icon: Inbox },
    { id: "import", label: "Import All", icon: Upload },
    { id: "admin", label: "Admin", icon: Settings, adminOnly: true },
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
            <Badge variant="secondary">{user.display_name}</Badge>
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
        {tab === "listen" && (
          <Card>
            <CardHeader>
              <CardTitle>Listen — Music, Audiobooks & Audio Podcasts (Phase 2)</CardTitle>
            </CardHeader>
            <CardContent className="space-y-3 text-sm text-muted-foreground">
              <p>
                The dedicated music/audiobook/podcast player experience arrives in Phase 2. Any
                audio files already in your sources are visible immediately in Pending.
              </p>
              <Button size="sm" variant="outline" onClick={() => setTab("pending")}>
                View Pending Files
              </Button>
            </CardContent>
          </Card>
        )}
        {tab === "read" && (
          <Card>
            <CardHeader>
              <CardTitle>Read — EPUB & PDF E-Reader (Phase 2)</CardTitle>
            </CardHeader>
            <CardContent className="space-y-3 text-sm text-muted-foreground">
              <p>
                The dedicated EPUB & progressive ranged PDF e-reader arrives in Phase 2. Any ebook
                files already in your sources are indexed in Pending.
              </p>
              <Button size="sm" variant="outline" onClick={() => setTab("pending")}>
                View Pending Files
              </Button>
            </CardContent>
          </Card>
        )}
        {tab === "pending" && <PendingTab onPlayItem={setActivePlayback} />}
        {tab === "import" && <ImportAllTab />}
        {tab === "admin" && (user.is_admin || user.is_owner) && <AdminTab />}
      </main>

      {activePlayback && (
        <VideoPlayerModal
          itemId={activePlayback.id}
          title={activePlayback.title}
          startPositionMs={activePlayback.startPositionMs}
          onClose={() => setActivePlayback(null)}
        />
      )}
    </div>
  );
}
