import { useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { Cloud, Folder, FolderOpen, HardDrive, Library, Plus, RefreshCw, UserPlus, Users } from "lucide-react";
import type { LibraryDto, SourceDto, StorageConnectionDto } from "@prism/api-client";
import { Badge, Button, Card, Dialog, Field, Input, Segmented, Select } from "@prism/ui";
import { prismClient } from "../lib/store";
import { errorText, toast } from "../lib/toast";
import { DesktopWorkerCard } from "./DesktopWorkerCard";
import { FeatureSettingsCard } from "./FeatureSettingsCard";
import { EmptyState } from "./LibraryFilter";
import { ActionButton, PageActions } from "./PageActions";

type ContentType = LibraryDto["content_type"];

const CONTENT_TYPES: { value: ContentType; label: string }[] = [
  { value: "mixed", label: "Mixed" },
  { value: "movies", label: "Movies" },
  { value: "tv", label: "TV shows" },
  { value: "music", label: "Music" },
  { value: "audiobooks", label: "Audiobooks" },
  { value: "podcasts", label: "Podcasts" },
  { value: "ebooks", label: "Books" },
];

type DialogKind = "source" | "connection" | "library" | "user" | "tmdb" | "relay" | null;

export function AdminTab({ section, onSection }: { section: string; onSection: (section: string) => void }) {
  const [dialog, setDialog] = useState<DialogKind>(null);
  const close = () => setDialog(null);

  const connsQ = useQuery({ queryKey: ["admin-conns"], queryFn: () => prismClient.listStorageConnections() });
  const sourcesQ = useQuery({ queryKey: ["admin-sources"], queryFn: () => prismClient.listSources() });
  const libsQ = useQuery({ queryKey: ["libraries"], queryFn: () => prismClient.getLibraries() });

  return (
    <div className="space-y-6" data-testid="admin-tab">
      {section === "settings" && (
        <>
          <DesktopWorkerCard />
          <IntegrationsCard onEdit={setDialog} />
          <FeatureSettingsCard />
        </>
      )}

      {section === "storage" && (
        <>
          <PageActions>
            <ActionButton icon={Cloud} label="Add S3" variant="outline" onClick={() => setDialog("connection")} data-testid="admin-add-connection" />
            <ActionButton icon={Plus} label="Add folder" onClick={() => setDialog("source")} data-testid="admin-add-source" />
          </PageActions>
          <SourcesList sources={sourcesQ.data} conns={connsQ.data} onAdd={() => setDialog("source")} />
          <ConnectionsList conns={connsQ.data} />
        </>
      )}

      {section === "libraries" && (
        <>
          <PageActions>
            <ActionButton icon={Plus} label="New library" onClick={() => setDialog("library")} data-testid="admin-add-library" />
          </PageActions>
          <LibrariesList libs={libsQ.data} sources={sourcesQ.data} onAdd={() => setDialog("library")} />
        </>
      )}

      {section === "users" && (
        <>
          <PageActions>
            <ActionButton icon={UserPlus} label="Add user" onClick={() => setDialog("user")} data-testid="admin-add-user" />
          </PageActions>
          <UsersList libs={libsQ.data} />
        </>
      )}

      {dialog === "source" && <SourceDialog conns={connsQ.data ?? []} onClose={close} onAddConnection={() => setDialog("connection")} />}
      {dialog === "connection" && <ConnectionDialog onClose={close} />}
      {dialog === "library" && (
        <LibraryDialog
          sources={sourcesQ.data ?? []}
          onClose={close}
          onAddSource={() => {
            onSection("storage");
            setDialog("source");
          }}
        />
      )}
      {dialog === "user" && <UserDialog onClose={close} />}
      {dialog === "tmdb" && <TmdbDialog onClose={close} />}
      {dialog === "relay" && <RelayDialog onClose={close} />}
    </div>
  );
}

// ---------- shared bits ----------

/** Runs a dialog's save: shows the worker's error in the dialog instead of dropping it. */
function useSubmit(fn: () => Promise<void>) {
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const submit = async () => {
    setBusy(true);
    setError(null);
    try {
      await fn();
    } catch (err) {
      setError(errorText(err));
    } finally {
      setBusy(false);
    }
  };
  return { busy, error, submit };
}

function DialogFooter({ onClose, busy, label, testid }: { onClose: () => void; busy: boolean; label: string; testid?: string }) {
  return (
    <>
      <Button type="button" variant="ghost" size="sm" onClick={onClose}>
        Cancel
      </Button>
      <Button type="submit" size="sm" disabled={busy} data-testid={testid}>
        {busy ? "Saving…" : label}
      </Button>
    </>
  );
}

function ListCard({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="space-y-2">
      <h2 className="px-1 text-xs font-medium uppercase tracking-wide text-muted-foreground">{title}</h2>
      <Card className="divide-y divide-border overflow-hidden">{children}</Card>
    </section>
  );
}

function Row({ icon, title, detail, children }: { icon?: ReactNode; title: ReactNode; detail?: ReactNode; children?: ReactNode }) {
  return (
    <div className="flex items-center gap-3 px-4 py-3">
      {icon && <div className="shrink-0 text-muted-foreground">{icon}</div>}
      <div className="min-w-0 flex-1">
        <div className="flex flex-wrap items-center gap-2 text-sm font-medium">{title}</div>
        {detail && <div className="truncate text-xs text-muted-foreground">{detail}</div>}
      </div>
      {children && <div className="flex shrink-0 items-center gap-1.5">{children}</div>}
    </div>
  );
}

function ScanButton({ run }: { run: () => Promise<string> }) {
  const [busy, setBusy] = useState(false);
  return (
    <Button
      size="sm"
      variant="outline"
      disabled={busy}
      onClick={async () => {
        setBusy(true);
        try {
          toast(await run());
        } catch (err) {
          toast(errorText(err), "error");
        } finally {
          setBusy(false);
        }
      }}
    >
      <RefreshCw className={busy ? "h-3.5 w-3.5 animate-spin" : "h-3.5 w-3.5"} /> Scan
    </Button>
  );
}

// ---------- settings ----------

function IntegrationsCard({ onEdit }: { onEdit: (d: DialogKind) => void }) {
  const provQ = useQuery({ queryKey: ["admin-providers"], queryFn: () => prismClient.getProviderSettings() });
  const relayQ = useQuery({ queryKey: ["admin-relay"], queryFn: () => prismClient.getRelaySettings() });
  return (
    <ListCard title="Integrations">
      <Row title="TMDB" detail="Movie and TV metadata">
        <Badge variant={provQ.data?.tmdb_configured ? "success" : "warning"}>
          {provQ.data?.tmdb_configured ? "Configured" : "Not set"}
        </Badge>
        <Button size="sm" variant="outline" onClick={() => onEdit("tmdb")} data-testid="admin-edit-tmdb">
          {provQ.data?.tmdb_configured ? "Change key" : "Set key"}
        </Button>
      </Row>
      <Row title="Relay" detail={relayQ.data?.relay_url || "Remote access when direct connections fail"}>
        <Badge variant={relayQ.data?.enabled ? "default" : "outline"}>{relayQ.data?.enabled ? "On" : "Off"}</Badge>
        <Button size="sm" variant="outline" onClick={() => onEdit("relay")} data-testid="admin-edit-relay">
          Configure
        </Button>
      </Row>
    </ListCard>
  );
}

function TmdbDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const [key, setKey] = useState("");
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.updateProviderSettings({ tmdb_configured: true, tmdb_api_key: key.trim() });
    await qc.invalidateQueries({ queryKey: ["admin-providers"] });
    toast("TMDB key saved");
    onClose();
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title="TMDB API key"
      onSubmit={submit}
      error={error}
      footer={<DialogFooter onClose={onClose} busy={busy} label="Save" testid="admin-tmdb-save" />}
    >
      <Field label="API key or read access token">
        <Input type="password" value={key} onChange={(e) => setKey(e.target.value)} required data-testid="admin-tmdb-input" />
      </Field>
    </Dialog>
  );
}

function RelayDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const current = qc.getQueryData<{ enabled: boolean; relay_url?: string | null }>(["admin-relay"]);
  const [url, setUrl] = useState(current?.relay_url ?? "");
  const [secret, setSecret] = useState("");
  const [enabled, setEnabled] = useState(current?.enabled ?? true);
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.updateRelaySettings({
      enabled,
      relay_url: url.trim() || null,
      worker_secret: secret || null,
      connected: false,
    });
    await qc.invalidateQueries({ queryKey: ["admin-relay"] });
    toast("Relay saved");
    onClose();
  });
  return (
    <Dialog open onClose={onClose} title="Relay" onSubmit={submit} error={error} footer={<DialogFooter onClose={onClose} busy={busy} label="Save" />}>
      <Field label="Relay URL">
        <Input placeholder="https://relay.example.com" value={url} onChange={(e) => setUrl(e.target.value)} />
      </Field>
      <Field label="Worker secret">
        <Input type="password" placeholder="Unchanged" value={secret} onChange={(e) => setSecret(e.target.value)} />
      </Field>
      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
        Use the relay
      </label>
    </Dialog>
  );
}

// ---------- storage ----------

function SourcesList({ sources, conns, onAdd }: { sources?: SourceDto[]; conns?: StorageConnectionDto[]; onAdd: () => void }) {
  const qc = useQueryClient();
  if (!sources) return null;
  if (sources.length === 0) {
    return (
      <EmptyState icon={HardDrive} title="No media folders">
        <Button size="sm" onClick={onAdd} className="mt-2">
          <Plus className="h-4 w-4" /> Add folder
        </Button>
      </EmptyState>
    );
  }
  const connName = (id?: string | null) => conns?.find((c) => c.id === id)?.name ?? "S3";
  return (
    <ListCard title="Sources">
      {sources.map((s) => (
        <Row
          key={s.id}
          icon={s.driver_kind === "s3" ? <Cloud className="h-4 w-4" /> : <Folder className="h-4 w-4" />}
          title={
            <>
              {s.name}
              {s.driver_kind === "s3" && <Badge variant="outline">{connName(s.storage_connection_id)}</Badge>}
              {s.encrypt_s3 && <Badge variant="outline">Encrypted</Badge>}
              {s.status !== "online" && <Badge variant="warning">{s.status}</Badge>}
            </>
          }
          detail={s.last_error ? <span className="text-red-300">{s.last_error}</span> : s.root_path_or_prefix}
        >
          <ScanButton
            run={async () => {
              const r = await prismClient.scanSource(s.id);
              await qc.invalidateQueries({ queryKey: ["pending"] });
              return `${s.name}: ${r.total_objects} file${r.total_objects === 1 ? "" : "s"}`;
            }}
          />
        </Row>
      ))}
    </ListCard>
  );
}

function ConnectionsList({ conns }: { conns?: StorageConnectionDto[] }) {
  const [cors, setCors] = useState<{ name: string; message: string; ok: boolean; json: string } | null>(null);
  if (!conns || conns.length === 0) return null;
  return (
    <>
      <ListCard title="S3 connections">
        {conns.map((c) => (
          <Row key={c.id} icon={<Cloud className="h-4 w-4" />} title={c.name} detail={`${c.bucket} · ${c.endpoint_url ?? c.region}`}>
            <Button
              size="sm"
              variant="outline"
              onClick={async () => {
                try {
                  const res = await prismClient.testStorageConnection(c.id);
                  setCors({ name: c.name, message: res.message, ok: res.ok, json: JSON.stringify(res.recommended_cors_json, null, 2) });
                } catch (err) {
                  toast(errorText(err), "error");
                }
              }}
            >
              Test
            </Button>
          </Row>
        ))}
      </ListCard>
      <Dialog
        open={cors !== null}
        onClose={() => setCors(null)}
        title={cors?.name ?? ""}
        footer={
          <Button size="sm" onClick={() => setCors(null)}>
            Done
          </Button>
        }
      >
        <Badge variant={cors?.ok ? "success" : "warning"}>{cors?.message}</Badge>
        <Field label="Recommended bucket CORS">
          <pre className="max-h-64 overflow-auto rounded-md bg-zinc-950 p-3 text-[11px]">{cors?.json}</pre>
        </Field>
      </Dialog>
    </>
  );
}

function baseName(path: string): string {
  const parts = path.replace(/[\\/]+$/, "").split(/[\\/]/);
  return parts[parts.length - 1] ?? "";
}

function SourceDialog({
  conns,
  onClose,
  onAddConnection,
}: {
  conns: StorageConnectionDto[];
  onClose: () => void;
  onAddConnection: () => void;
}) {
  const qc = useQueryClient();
  const [kind, setKind] = useState<"local_fs" | "s3">("local_fs");
  const [name, setName] = useState("");
  const [root, setRoot] = useState("");
  const [connId, setConnId] = useState(conns[0]?.id ?? "");
  const [encrypt, setEncrypt] = useState(true);
  const pickFolder = window.__PRISM_PLATFORM__?.pickLocalFolder;

  const { busy, error, submit } = useSubmit(async () => {
    const path = root.trim();
    const created = await prismClient.createSource({
      name: name.trim() || baseName(path) || "Media",
      driver_kind: kind,
      storage_connection_id: kind === "s3" ? connId || null : null,
      encrypt_s3: kind === "s3" && encrypt,
      s3_filename_mode: "object_id",
      root_path_or_prefix: path,
      access_mode: "read_write",
      watch_enabled: kind === "local_fs",
    });
    await qc.invalidateQueries({ queryKey: ["admin-sources"] });
    toast(`Added ${created.name}`);
    onClose();
  });

  return (
    <Dialog
      open
      onClose={onClose}
      title="Add source"
      onSubmit={submit}
      error={error}
      footer={<DialogFooter onClose={onClose} busy={busy} label="Add" testid="admin-source-submit" />}
      data-testid="admin-source-dialog"
    >
      <Segmented
        value={kind}
        onChange={setKind}
        options={[
          { value: "local_fs", label: "Folder" },
          { value: "s3", label: "S3 bucket", testid: "admin-source-kind-s3" },
        ]}
      />
      {kind === "local_fs" ? (
        <Field label="Folder on the worker" hint="An absolute path the worker can read, e.g. /Volumes/Media/Movies or ~/Movies">
          <div className="flex gap-2">
            <Input
              placeholder="/path/to/media"
              value={root}
              onChange={(e) => setRoot(e.target.value)}
              required
              data-testid="admin-source-root"
            />
            {pickFolder && (
              <Button
                type="button"
                variant="outline"
                size="sm"
                className="h-9 shrink-0"
                onClick={async () => {
                  const picked = await pickFolder();
                  if (picked) setRoot(picked);
                }}
              >
                <FolderOpen className="h-4 w-4" /> Browse
              </Button>
            )}
          </div>
        </Field>
      ) : conns.length === 0 ? (
        <div className="space-y-2 rounded-md border border-dashed border-border p-4 text-sm">
          <p>Add an S3 connection first.</p>
          <Button type="button" size="sm" variant="outline" onClick={onAddConnection}>
            <Cloud className="h-4 w-4" /> Add S3 connection
          </Button>
        </div>
      ) : (
        <>
          <Field label="Connection">
            <Select value={connId} onChange={(e) => setConnId(e.target.value)}>
              {conns.map((c) => (
                <option key={c.id} value={c.id}>
                  {c.name} ({c.bucket})
                </option>
              ))}
            </Select>
          </Field>
          <Field label="Prefix">
            <Input placeholder="movies/" value={root} onChange={(e) => setRoot(e.target.value)} required data-testid="admin-source-root" />
          </Field>
          <label className="flex items-center gap-2 text-sm">
            <input type="checkbox" checked={encrypt} onChange={(e) => setEncrypt(e.target.checked)} />
            Encrypt files stored in the bucket
          </label>
        </>
      )}
      <Field label="Name">
        <Input
          placeholder={baseName(root.trim()) || "Movies"}
          value={name}
          onChange={(e) => setName(e.target.value)}
          data-testid="admin-source-name"
        />
      </Field>
    </Dialog>
  );
}

function ConnectionDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [endpoint, setEndpoint] = useState("");
  const [region, setRegion] = useState("us-east-1");
  const [bucket, setBucket] = useState("");
  const [access, setAccess] = useState("");
  const [secret, setSecret] = useState("");
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.createStorageConnection({
      name: name.trim() || bucket.trim(),
      endpoint_url: endpoint.trim() || null,
      region: region.trim() || "us-east-1",
      bucket: bucket.trim(),
      access_key_id: access.trim(),
      secret_access_key: secret,
      path_style: true,
      presign_public_endpoint_url: null,
    });
    await qc.invalidateQueries({ queryKey: ["admin-conns"] });
    toast("Connection added");
    onClose();
  });
  return (
    <Dialog open onClose={onClose} title="Add S3 connection" onSubmit={submit} error={error} footer={<DialogFooter onClose={onClose} busy={busy} label="Add" />}>
      <div className="grid grid-cols-2 gap-3">
        <Field label="Bucket">
          <Input value={bucket} onChange={(e) => setBucket(e.target.value)} required />
        </Field>
        <Field label="Region">
          <Input value={region} onChange={(e) => setRegion(e.target.value)} />
        </Field>
      </div>
      <Field label="Endpoint URL" hint="Leave empty for AWS">
        <Input placeholder="http://127.0.0.1:9000" value={endpoint} onChange={(e) => setEndpoint(e.target.value)} />
      </Field>
      <div className="grid grid-cols-2 gap-3">
        <Field label="Access key">
          <Input value={access} onChange={(e) => setAccess(e.target.value)} required autoComplete="off" />
        </Field>
        <Field label="Secret key">
          <Input type="password" value={secret} onChange={(e) => setSecret(e.target.value)} required autoComplete="off" />
        </Field>
      </div>
      <Field label="Name">
        <Input placeholder={bucket || "My bucket"} value={name} onChange={(e) => setName(e.target.value)} />
      </Field>
    </Dialog>
  );
}

// ---------- libraries ----------

function LibrariesList({ libs, sources, onAdd }: { libs?: LibraryDto[]; sources?: SourceDto[]; onAdd: () => void }) {
  const qc = useQueryClient();
  if (!libs) return null;
  if (libs.length === 0) {
    return (
      <EmptyState icon={Library} title="No libraries">
        <Button size="sm" onClick={onAdd} className="mt-2">
          <Plus className="h-4 w-4" /> New library
        </Button>
      </EmptyState>
    );
  }
  const sourceNames = (l: LibraryDto) =>
    l.sources.map((a) => sources?.find((s) => s.id === a.source_id)?.name).filter(Boolean).join(", ") || "No sources";
  return (
    <ListCard title="Libraries">
      {libs.map((l) => (
        <Row
          key={l.id}
          icon={<Library className="h-4 w-4" />}
          title={
            <>
              {l.name}
              <Badge variant="outline">{CONTENT_TYPES.find((t) => t.value === l.content_type)?.label ?? l.content_type}</Badge>
            </>
          }
          detail={sourceNames(l)}
        >
          <ScanButton
            run={async () => {
              await prismClient.scanLibrary(l.id);
              await qc.invalidateQueries({ queryKey: ["pending"] });
              return `Scanning ${l.name}`;
            }}
          />
        </Row>
      ))}
    </ListCard>
  );
}

function LibraryDialog({ sources, onClose, onAddSource }: { sources: SourceDto[]; onClose: () => void; onAddSource: () => void }) {
  const qc = useQueryClient();
  const [name, setName] = useState("");
  const [type, setType] = useState<ContentType>("mixed");
  const [picked, setPicked] = useState<string[]>(sources.length === 1 ? [sources[0]!.id] : []);
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.createLibrary({
      name: name.trim(),
      content_type: type,
      description: null,
      default_upload_source_id: picked[0] ?? null,
      default_upload_subpath: null,
      sources: picked.map((sid, idx) => ({
        source_id: sid,
        priority: idx,
        include_globs: [],
        exclude_globs: [],
        allow_uploads: true,
      })),
    });
    await Promise.all(
      [["libraries"], ["pending"], ["watch-home"]].map((queryKey) => qc.invalidateQueries({ queryKey })),
    );
    toast(picked.length ? `Created ${name.trim()}; scanning` : `Created ${name.trim()}`);
    onClose();
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title="New library"
      onSubmit={submit}
      error={error}
      footer={<DialogFooter onClose={onClose} busy={busy} label="Create" testid="admin-lib-submit" />}
      data-testid="admin-library-dialog"
    >
      <Field label="Name">
        <Input value={name} onChange={(e) => setName(e.target.value)} required data-testid="admin-lib-name" />
      </Field>
      <Field label="Content">
        <Select value={type} onChange={(e) => setType(e.target.value as ContentType)} data-testid="admin-lib-type">
          {CONTENT_TYPES.map((t) => (
            <option key={t.value} value={t.value}>
              {t.label}
            </option>
          ))}
        </Select>
      </Field>
      <div className="space-y-1.5">
        <span className="text-xs font-medium text-muted-foreground">Sources</span>
        {sources.length === 0 ? (
          <div className="space-y-2 rounded-md border border-dashed border-border p-4 text-sm">
            <p>No sources yet. A library reads its media from one or more sources.</p>
            <Button type="button" size="sm" variant="outline" onClick={onAddSource}>
              <Plus className="h-4 w-4" /> Add folder
            </Button>
          </div>
        ) : (
          <div className="divide-y divide-border rounded-md border border-border">
            {sources.map((s) => (
              <label key={s.id} className="flex cursor-pointer items-center gap-3 px-3 py-2 text-sm">
                <input
                  type="checkbox"
                  checked={picked.includes(s.id)}
                  onChange={(e) => setPicked((prev) => (e.target.checked ? [...prev, s.id] : prev.filter((id) => id !== s.id)))}
                />
                <span className="min-w-0 flex-1">
                  <span className="block font-medium">{s.name}</span>
                  <span className="block truncate text-xs text-muted-foreground">{s.root_path_or_prefix}</span>
                </span>
              </label>
            ))}
          </div>
        )}
      </div>
    </Dialog>
  );
}

// ---------- users ----------

function UsersList({ libs }: { libs?: LibraryDto[] }) {
  const usersQ = useQuery({ queryKey: ["admin-users"], queryFn: () => prismClient.listUsers() });
  if (!usersQ.data) return null;
  if (usersQ.data.length === 0) return <EmptyState icon={Users} title="No users" />;
  return (
    <ListCard title="Users">
      {usersQ.data.map((u) => (
        <Row
          key={u.id}
          title={
            <>
              {u.display_name}
              <Badge variant={u.is_admin ? "default" : "secondary"}>{u.is_owner ? "Owner" : u.is_admin ? "Admin" : "Member"}</Badge>
              {u.is_disabled && <Badge variant="warning">Disabled</Badge>}
            </>
          }
          detail={`@${u.username}`}
        >
          {!u.is_admin && libs && libs.length > 0 && (
            <Button
              size="sm"
              variant="outline"
              onClick={async () => {
                try {
                  await prismClient.setUserPermissions(u.id, {
                    permissions: libs.map((l) => ({ library_id: l.id, access_level: "read", can_delete: false, can_download: true })),
                  });
                  toast(`${u.display_name} can read all libraries`);
                } catch (err) {
                  toast(errorText(err), "error");
                }
              }}
            >
              Grant read access
            </Button>
          )}
        </Row>
      ))}
    </ListCard>
  );
}

function UserDialog({ onClose }: { onClose: () => void }) {
  const qc = useQueryClient();
  const [username, setUsername] = useState("");
  const [displayName, setDisplayName] = useState("");
  const [password, setPassword] = useState("");
  const [isAdmin, setIsAdmin] = useState(false);
  const { busy, error, submit } = useSubmit(async () => {
    await prismClient.createUser({
      username: username.trim(),
      display_name: displayName.trim() || username.trim(),
      password,
      is_admin: isAdmin,
      max_bitrate_bps: null,
      content_rating_limit: null,
    });
    await qc.invalidateQueries({ queryKey: ["admin-users"] });
    toast(`Added ${username.trim()}`);
    onClose();
  });
  return (
    <Dialog open onClose={onClose} title="Add user" onSubmit={submit} error={error} footer={<DialogFooter onClose={onClose} busy={busy} label="Add" />}>
      <Field label="Username">
        <Input value={username} onChange={(e) => setUsername(e.target.value)} required autoComplete="off" />
      </Field>
      <Field label="Display name">
        <Input placeholder={username} value={displayName} onChange={(e) => setDisplayName(e.target.value)} />
      </Field>
      <Field label="Password" hint="At least 6 characters">
        <Input type="password" value={password} onChange={(e) => setPassword(e.target.value)} required minLength={6} autoComplete="new-password" />
      </Field>
      <label className="flex items-center gap-2 text-sm">
        <input type="checkbox" checked={isAdmin} onChange={(e) => setIsAdmin(e.target.checked)} />
        Admin
      </label>
    </Dialog>
  );
}
