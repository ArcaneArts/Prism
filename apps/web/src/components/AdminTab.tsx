import { useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { RefreshCw } from "lucide-react";
import { Badge, Button, Card, CardContent, CardHeader, CardTitle, Input } from "@prism/ui";
import { prismClient } from "../lib/store";
import { DesktopWorkerCard } from "./DesktopWorkerCard";
import { FeatureSettingsCard } from "./FeatureSettingsCard";

export function AdminTab({ section }: { section: string }) {
  const qc = useQueryClient();
  const [tmdbKey, setTmdbKey] = useState("");
  const [relayUrl, setRelayUrl] = useState("");
  const [relaySecret, setRelaySecret] = useState("");
  const [relayEnabled, setRelayEnabled] = useState(false);

  // S3 Connection form
  const [connName, setConnName] = useState("MinIO S3");
  const [connEndpoint, setConnEndpoint] = useState("http://127.0.0.1:9000");
  const [connBucket, setConnBucket] = useState("prism");
  const [connAccess, setConnAccess] = useState("minioadmin");
  const [connSecret, setConnSecret] = useState("minioadmin");
  const [corsPreview, setCorsPreview] = useState<string | null>(null);

  // Source form
  const [srcName, setSrcName] = useState("");
  const [srcDriver, setSrcDriver] = useState<"local_fs" | "s3">("local_fs");
  const [srcConnId, setSrcConnId] = useState("");
  const [srcRoot, setSrcRoot] = useState("");
  const [srcEncrypt, setSrcEncrypt] = useState(true);

  // Library form
  const [libName, setLibName] = useState("");
  const [libType, setLibType] = useState<"mixed" | "movies" | "tv">("mixed");
  const [libSourceIds, setLibSourceIds] = useState<string[]>([]);

  // User form
  const [newUsername, setNewUsername] = useState("");
  const [newPassword, setNewPassword] = useState("");
  const [newIsAdmin, setNewIsAdmin] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);

  const connsQ = useQuery({
    queryKey: ["admin-conns"],
    queryFn: () => prismClient.listStorageConnections(),
  });
  const sourcesQ = useQuery({
    queryKey: ["admin-sources"],
    queryFn: () => prismClient.listSources(),
  });
  const libsQ = useQuery({
    queryKey: ["libraries"],
    queryFn: () => prismClient.getLibraries(),
  });
  const usersQ = useQuery({
    queryKey: ["admin-users"],
    queryFn: () => prismClient.listUsers(),
  });
  const provQ = useQuery({
    queryKey: ["admin-providers"],
    queryFn: () => prismClient.getProviderSettings(),
  });
  const relayQ = useQuery({
    queryKey: ["admin-relay"],
    queryFn: () => prismClient.getRelaySettings(),
  });

  async function saveTmdb(e: React.FormEvent) {
    e.preventDefault();
    await prismClient.updateProviderSettings({
      tmdb_configured: true,
      tmdb_api_key: tmdbKey,
    });
    setTmdbKey("");
    setNotice("TMDB key saved");
    await qc.invalidateQueries({ queryKey: ["admin-providers"] });
  }

  async function saveRelay(e: React.FormEvent) {
    e.preventDefault();
    await prismClient.updateRelaySettings({
      enabled: relayEnabled,
      relay_url: relayUrl || null,
      worker_secret: relaySecret || null,
      connected: false,
    });
    setNotice("Relay saved");
    await qc.invalidateQueries({ queryKey: ["admin-relay"] });
  }

  async function createConn(e: React.FormEvent) {
    e.preventDefault();
    await prismClient.createStorageConnection({
      name: connName,
      endpoint_url: connEndpoint || null,
      region: "us-east-1",
      bucket: connBucket,
      access_key_id: connAccess,
      secret_access_key: connSecret,
      path_style: true,
      presign_public_endpoint_url: null,
    });
    setNotice("Connection added");
    await qc.invalidateQueries({ queryKey: ["admin-conns"] });
  }

  async function createSource(e: React.FormEvent) {
    e.preventDefault();
    const chosenConn = srcConnId || connsQ.data?.[0]?.id || null;
    await prismClient.createSource({
      name: srcName,
      driver_kind: srcDriver,
      storage_connection_id: srcDriver === "s3" ? chosenConn : null,
      encrypt_s3: srcDriver === "s3" ? srcEncrypt : false,
      s3_filename_mode: "object_id",
      root_path_or_prefix: srcRoot,
      access_mode: "read_write",
      watch_enabled: srcDriver === "local_fs",
    });
    setSrcName("");
    setSrcRoot("");
    setNotice("Source added");
    await qc.invalidateQueries({ queryKey: ["admin-sources"] });
  }

  async function createLib(e: React.FormEvent) {
    e.preventDefault();
    await prismClient.createLibrary({
      name: libName,
      content_type: libType,
      description: null,
      default_upload_source_id: libSourceIds[0] ?? null,
      default_upload_subpath: null,
      sources: libSourceIds.map((sid, idx) => ({
        source_id: sid,
        priority: idx,
        include_globs: [],
        exclude_globs: [],
        allow_uploads: true,
      })),
    });
    setLibName("");
    setLibSourceIds([]);
    setNotice("Library created; scanning");
    await qc.invalidateQueries({ queryKey: ["libraries"] });
    await qc.invalidateQueries({ queryKey: ["pending"] });
    await qc.invalidateQueries({ queryKey: ["watch-home"] });
  }

  async function createUser(e: React.FormEvent) {
    e.preventDefault();
    await prismClient.createUser({
      username: newUsername,
      display_name: newUsername,
      password: newPassword,
      is_admin: newIsAdmin,
      max_bitrate_bps: null,
      content_rating_limit: null,
    });
    setNewUsername("");
    setNewPassword("");
    setNotice("User added");
    await qc.invalidateQueries({ queryKey: ["admin-users"] });
  }

  return (
    <div className="space-y-6" data-testid="admin-tab">
      {notice && (
        <div className="flex justify-end">
          <Badge variant="success">{notice}</Badge>
        </div>
      )}

      {section === "settings" && (
        <>
          <DesktopWorkerCard />
          <div className="grid grid-cols-1 lg:grid-cols-2 gap-6">
        <Card>
          <CardHeader>
            <CardTitle className="text-sm">Metadata</CardTitle>
          </CardHeader>
          <CardContent className="space-y-3">
            <form onSubmit={saveTmdb} className="space-y-2">
              <div className="flex items-center justify-between">
                <label className="text-xs font-medium">TMDB API key</label>
                <Badge variant={provQ.data?.tmdb_configured ? "success" : "warning"}>
                  {provQ.data?.tmdb_configured ? "Configured" : "Not set"}
                </Badge>
              </div>
              <div className="flex gap-2">
                <Input
                  type="password"
                  placeholder="API key or read access token"
                  value={tmdbKey}
                  onChange={(e) => setTmdbKey(e.target.value)}
                  data-testid="admin-tmdb-input"
                />
                <Button type="submit" size="sm" data-testid="admin-tmdb-save">
                  Save
                </Button>
              </div>
            </form>

          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle className="text-sm">Relay</CardTitle>
          </CardHeader>
          <CardContent className="space-y-3">
            <form onSubmit={saveRelay} className="space-y-2">
              <div className="flex items-center justify-between">
                <label className="text-xs font-medium">Relay URL</label>
                <Badge variant={relayQ.data?.enabled ? "default" : "outline"}>
                  {relayQ.data?.enabled ? "On" : "Off"}
                </Badge>
              </div>
              <Input
                placeholder="https://relay.example.com"
                value={relayUrl}
                onChange={(e) => setRelayUrl(e.target.value)}
              />
              <div className="flex gap-2 items-center">
                <Input
                  type="password"
                  placeholder="Relay secret"
                  value={relaySecret}
                  onChange={(e) => setRelaySecret(e.target.value)}
                />
                <label className="text-xs flex items-center gap-1 shrink-0">
                  <input
                    type="checkbox"
                    checked={relayEnabled}
                    onChange={(e) => setRelayEnabled(e.target.checked)}
                  />
                  Enable
                </label>
                <Button type="submit" size="sm">
                  Save
                </Button>
              </div>
            </form>
          </CardContent>
        </Card>
          </div>
          <FeatureSettingsCard />
        </>
      )}

      {section === "storage" && (
        <div className="grid grid-cols-1 lg:grid-cols-2 gap-6">
        <Card>
          <CardHeader>
            <CardTitle className="text-sm">Sources</CardTitle>
          </CardHeader>
          <CardContent className="space-y-3">
            <form onSubmit={createSource} className="space-y-2">
              <div className="flex gap-2">
                <Input
                  placeholder="Name"
                  value={srcName}
                  onChange={(e) => setSrcName(e.target.value)}
                  required
                  data-testid="admin-source-name"
                />
                <select
                  className="h-9 rounded-md border border-input bg-background px-2 text-sm"
                  value={srcDriver}
                  onChange={(e) => setSrcDriver(e.target.value as "local_fs" | "s3")}
                >
                  <option value="local_fs">Folder</option>
                  <option value="s3">S3 prefix</option>
                </select>
              </div>
              {srcDriver === "s3" && (
                <div className="flex items-center gap-2">
                  <select
                    className="flex-1 h-9 rounded-md border border-input bg-background px-2 text-sm"
                    value={srcConnId}
                    onChange={(e) => setSrcConnId(e.target.value)}
                  >
                    {connsQ.data?.map((c) => (
                      <option key={c.id} value={c.id}>
                        {c.name} ({c.bucket})
                      </option>
                    ))}
                  </select>
                  <label className="text-xs flex items-center gap-1">
                    <input
                      type="checkbox"
                      checked={srcEncrypt}
                      onChange={(e) => setSrcEncrypt(e.target.checked)}
                    />
                    Encrypt
                  </label>
                </div>
              )}
              <div className="flex gap-2">
                <Input
                  placeholder={srcDriver === "local_fs" ? "/path/to/media" : "movies/"}
                  value={srcRoot}
                  onChange={(e) => setSrcRoot(e.target.value)}
                  required
                  data-testid="admin-source-root"
                />
                <Button type="submit" size="sm" data-testid="admin-source-submit">
                  Add
                </Button>
              </div>
            </form>
            <div className="space-y-1.5">
              {sourcesQ.data?.map((s) => (
                <div key={s.id} className="flex items-center justify-between text-xs border border-border rounded p-2">
                  <div className="min-w-0">
                    <strong>{s.name}</strong>{" "}
                    <Badge variant="outline">{s.encrypt_s3 ? "encrypted s3" : s.driver_kind}</Badge>
                    <div className="text-muted-foreground truncate">{s.root_path_or_prefix}</div>
                  </div>
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={async () => {
                      const r = await prismClient.scanSource(s.id);
                      setNotice(`Scanned ${r.total_objects} object(s).`);
                      await qc.invalidateQueries({ queryKey: ["pending"] });
                    }}
                  >
                    <RefreshCw className="h-3 w-3" /> Scan
                  </Button>
                </div>
              ))}
            </div>
          </CardContent>
        </Card>
        <Card>
          <CardHeader>
            <CardTitle className="text-sm">S3 connections</CardTitle>
          </CardHeader>
          <CardContent className="space-y-3">
            <form onSubmit={createConn} className="grid grid-cols-2 gap-2">
              <Input placeholder="Name" value={connName} onChange={(e) => setConnName(e.target.value)} />
              <Input placeholder="Bucket" value={connBucket} onChange={(e) => setConnBucket(e.target.value)} />
              <Input
                className="col-span-2"
                placeholder="Endpoint URL"
                value={connEndpoint}
                onChange={(e) => setConnEndpoint(e.target.value)}
              />
              <Input placeholder="Access key" value={connAccess} onChange={(e) => setConnAccess(e.target.value)} />
              <Input
                type="password"
                placeholder="Secret key"
                value={connSecret}
                onChange={(e) => setConnSecret(e.target.value)}
              />
              <Button type="submit" size="sm" className="col-span-2">
                Add connection
              </Button>
            </form>
            <div className="space-y-1.5">
              {connsQ.data?.map((c) => (
                <div key={c.id} className="flex items-center justify-between text-xs border border-border rounded p-2">
                  <span>
                    <strong>{c.name}</strong> · {c.bucket}
                  </span>
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={async () => {
                      const res = await prismClient.testStorageConnection(c.id);
                      setNotice(res.message);
                      setCorsPreview(JSON.stringify(res.recommended_cors_json, null, 2));
                    }}
                  >
                    Test
                  </Button>
                </div>
              ))}
            </div>
            {corsPreview && (
              <pre className="text-[10px] bg-zinc-900 p-2 rounded overflow-x-auto max-h-32">
                {corsPreview}
              </pre>
            )}
          </CardContent>
        </Card>
        </div>
      )}

      {section === "libraries" && (
        <div className="max-w-2xl">
        <Card>
          <CardHeader>
            <CardTitle className="text-sm">Libraries</CardTitle>
          </CardHeader>
          <CardContent className="space-y-4">
            <form onSubmit={createLib} className="space-y-2">
              <div className="flex gap-2">
                <Input
                  placeholder="Name"
                  value={libName}
                  onChange={(e) => setLibName(e.target.value)}
                  required
                  data-testid="admin-lib-name"
                />
                <select
                  className="h-9 rounded-md border border-input bg-background px-2 text-sm"
                  value={libType}
                  onChange={(e) => setLibType(e.target.value as "mixed" | "movies" | "tv")}
                >
                  <option value="mixed">Mixed</option>
                  <option value="movies">Movies</option>
                  <option value="tv">TV shows</option>
                </select>
              </div>
              <div className="flex flex-wrap gap-2">
                {sourcesQ.data?.map((s) => (
                  <label key={s.id} className="text-xs flex items-center gap-1 border border-border rounded px-2 py-1">
                    <input
                      type="checkbox"
                      checked={libSourceIds.includes(s.id)}
                      onChange={(e) =>
                        setLibSourceIds((prev) =>
                          e.target.checked ? [...prev, s.id] : prev.filter((id) => id !== s.id)
                        )
                      }
                    />
                    {s.name}
                  </label>
                ))}
              </div>
              <Button type="submit" size="sm" data-testid="admin-lib-submit">
                Create library
              </Button>
            </form>

            <div className="space-y-1.5">
              {libsQ.data?.map((l) => (
                <div key={l.id} className="flex items-center justify-between text-xs border border-border rounded p-2">
                  <span>
                    <strong>{l.name}</strong> · {l.content_type}
                  </span>
                  <Button
                    size="sm"
                    variant="outline"
                    onClick={async () => {
                      await prismClient.scanLibrary(l.id);
                      setNotice(`Scanning ${l.name}`);
                      await qc.invalidateQueries({ queryKey: ["pending"] });
                    }}
                  >
                    <RefreshCw className="h-3 w-3" /> Scan
                  </Button>
                </div>
              ))}
            </div>
          </CardContent>
        </Card>
        </div>
      )}

      {section === "users" && (
        <div className="max-w-2xl">
        <Card>
          <CardHeader>
            <CardTitle className="text-sm">Users</CardTitle>
          </CardHeader>
          <CardContent className="space-y-3">
            <div className="space-y-2">
              <form onSubmit={createUser} className="flex flex-wrap gap-2 items-center">
                <Input
                  className="flex-1 min-w-[120px]"
                  placeholder="Username"
                  value={newUsername}
                  onChange={(e) => setNewUsername(e.target.value)}
                  required
                />
                <Input
                  className="flex-1 min-w-[120px]"
                  type="password"
                  placeholder="Password"
                  value={newPassword}
                  onChange={(e) => setNewPassword(e.target.value)}
                  required
                  minLength={6}
                />
                <label className="text-xs flex items-center gap-1">
                  <input
                    type="checkbox"
                    checked={newIsAdmin}
                    onChange={(e) => setNewIsAdmin(e.target.checked)}
                  />
                  Admin
                </label>
                <Button type="submit" size="sm">
                  Add user
                </Button>
              </form>
              <div className="space-y-1">
                {usersQ.data?.map((u) => (
                  <div key={u.id} className="flex items-center justify-between text-xs border border-border rounded p-2">
                    <span>
                      <strong>{u.username}</strong> ({u.display_name})
                    </span>
                    <div className="flex items-center gap-1.5">
                      <Badge variant={u.is_admin ? "default" : "secondary"}>
                        {u.is_owner ? "Owner" : u.is_admin ? "Admin" : "Member"}
                      </Badge>
                      {!u.is_admin && libsQ.data && libsQ.data.length > 0 && (
                        <Button
                          size="sm"
                          variant="outline"
                          onClick={async () => {
                            await prismClient.setUserPermissions(u.id, {
                              permissions: libsQ.data!.map((l) => ({
                                library_id: l.id,
                                access_level: "read",
                                can_delete: false,
                                can_download: true,
                              })),
                            });
                            setNotice(`${u.username} can read all libraries`);
                          }}
                        >
                          Grant read access
                        </Button>
                      )}
                    </div>
                  </div>
                ))}
              </div>
            </div>
          </CardContent>
        </Card>
        </div>
      )}
    </div>
  );
}
