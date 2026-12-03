import { useState } from "react";
import { Film, Headphones, BookOpen, Inbox, Upload, Settings } from "lucide-react";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle } from "@prism/ui";

type NavTab = "watch" | "listen" | "read" | "pending" | "import" | "admin";

export function App() {
  const [tab, setTab] = useState<NavTab>("watch");

  const navItems: { id: NavTab; label: string; icon: typeof Film; badge?: string }[] = [
    { id: "watch", label: "Watch", icon: Film },
    { id: "listen", label: "Listen", icon: Headphones, badge: "Phase 2" },
    { id: "read", label: "Read", icon: BookOpen, badge: "Phase 2" },
    { id: "pending", label: "Pending", icon: Inbox },
    { id: "import", label: "Import All", icon: Upload },
    { id: "admin", label: "Admin", icon: Settings },
  ];

  return (
    <div className="min-h-screen bg-background text-foreground flex flex-col">
      <header className="sticky top-0 z-20 border-b border-border bg-background/80 backdrop-blur">
        <div className="mx-auto flex h-14 max-w-7xl items-center justify-between px-4">
          <div className="flex items-center gap-6">
            <span className="text-lg font-bold tracking-tight bg-gradient-to-r from-violet-400 to-cyan-400 bg-clip-text text-transparent">
              PRISM
            </span>
            <nav className="flex items-center gap-1">
              {navItems.map((item) => {
                const Icon = item.icon;
                const active = tab === item.id;
                return (
                  <Button
                    key={item.id}
                    variant={active ? "secondary" : "ghost"}
                    size="sm"
                    onClick={() => setTab(item.id)}
                  >
                    <Icon className="h-4 w-4" />
                    <span>{item.label}</span>
                    {item.badge && <Badge variant="outline">{item.badge}</Badge>}
                  </Button>
                );
              })}
            </nav>
          </div>
          <Badge variant="default">V1 Scaffold</Badge>
        </div>
      </header>

      <main className="mx-auto w-full max-w-7xl flex-1 p-6">
        <Card>
          <CardHeader>
            <CardTitle className="capitalize">{tab}</CardTitle>
          </CardHeader>
          <CardContent className="text-sm text-muted-foreground">
            Prism Phase 1 workspace shell initialized. Backend & full Watch/Import/Admin views
            will be wired across Cycles 2–7.
          </CardContent>
        </Card>
      </main>
    </div>
  );
}
