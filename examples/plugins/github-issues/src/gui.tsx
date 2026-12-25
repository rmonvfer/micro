import {
  Alert,
  Badge,
  Button,
  Column,
  EmptyState,
  FilterMenu,
  ListRow,
  Markdown,
  MarkdownComposer,
  Page,
  PageHeader,
  Row,
  Scroll,
  SearchInput,
  Split,
  Text,
  VirtualList,
  useAuth,
  useEffect,
  useEntityLinks,
  useState,
} from "@micro/ui";
import { GitHubClient, type GitHubComment, type GitHubIssue } from "./github-client.ts";

export default function register(micro: any) {
  const client = new GitHubClient(micro);

  function IssuesPage() {
    const auth = useAuth("github");
    const [repo, setRepo] = useState("");
    const [query, setQuery] = useState("");
    const [stateFilter, setStateFilter] = useState<"open" | "closed" | "all">("open");
    const [issues, setIssues] = useState<GitHubIssue[]>([]);
    const [selected, setSelected] = useState<GitHubIssue | null>(null);
    const [comments, setComments] = useState<GitHubComment[]>([]);
    const [draftComment, setDraftComment] = useState("");
    const [error, setError] = useState<string | null>(null);
    const [loading, setLoading] = useState(false);

    const entityKey = selected && repo ? `${repo}#${selected.number}` : "";
    const linked = useEntityLinks(
      entityKey ? { kind: "github_issue", key: entityKey } : { kind: "__none__" },
    );

    async function refresh(targetRepo = repo, targetState = stateFilter) {
      if (!targetRepo) return;
      setLoading(true);
      setError(null);
      try {
        const list = await client.listIssues(targetRepo, targetState);
        setIssues(list);
        if (!selected && list.length > 0) {
          setSelected(list[0]);
        }
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setLoading(false);
      }
    }

    useEffect(() => {
      let cancelled = false;
      (async () => {
        try {
          const projects = await micro.harness.projects.list();
          const active = projects.find((p: any) => p.active) ?? projects[0];
          const git = active ? await micro.harness.projects.gitInfo(active.root) : null;
          const detected = git?.githubRepo ?? null;
          const configured = await micro.settings.get("defaultRepo");
          const initial = detected || configured || "";
          if (!cancelled && initial) {
            setRepo(initial);
            await refresh(initial, stateFilter);
          }
        } catch (err) {
          if (!cancelled) {
            setError(err instanceof Error ? err.message : String(err));
          }
        }
      })();
      return () => {
        cancelled = true;
      };
    }, []);

    useEffect(() => {
      if (!selected || !repo) {
        setComments([]);
        return;
      }
      let cancelled = false;
      client
        .listComments(repo, selected.number)
        .then((list) => {
          if (!cancelled) setComments(list);
        })
        .catch((err) => {
          if (!cancelled) {
            setError(err instanceof Error ? err.message : String(err));
          }
        });
      return () => {
        cancelled = true;
      };
    }, [repo, selected?.number]);

    const filtered = issues.filter((issue) => {
      if (!query.trim()) return true;
      const q = query.toLowerCase();
      return (
        issue.title.toLowerCase().includes(q) ||
        String(issue.number).includes(q)
      );
    });

    async function startWork(issue: GitHubIssue) {
      setError(null);
      try {
        const projects = await micro.harness.projects.list();
        const active = projects.find((p: any) => p.active) ?? projects[0];
        const prompt = `Work on GitHub issue #${issue.number}: ${issue.title}\n\n${issue.body ?? ""}`;
        const res = await micro.harness.threads.create({
          projectRoot: active?.root,
          prompt,
        });
        if (res?.sessionId && repo) {
          await micro.harness.links.link(res.sessionId, {
            kind: "github_issue",
            key: `${repo}#${issue.number}`,
            displayKey: `#${issue.number}`,
            title: issue.title,
            url: issue.html_url,
          });
        }
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      }
    }

    return (
      <Page>
        <PageHeader
          title="GitHub Issues"
          subtitle={repo || "Select or detect a repository"}
          icon="circle-dot"
          actions={
            <Row gap={2}>
              {!auth.connected && (
                <Button
                  label="Sign in to GitHub"
                  variant="primary"
                  onClick={() => auth.signIn()}
                />
              )}
              <Button
                label={loading ? "Refreshing…" : "Refresh"}
                disabled={loading}
                onClick={() => refresh()}
              />
            </Row>
          }
        />
        {error && <Alert tone="danger" title="Request failed" description={error} />}
        <Split
          ratio={0.4}
          left={
            <Column fill gap={2} padding={2}>
              <Row gap={2}>
                <SearchInput
                  value={query}
                  placeholder="Filter issues…"
                  onChange={(v: string) => setQuery(v)}
                />
                <FilterMenu
                  label={stateFilter}
                  value={stateFilter}
                  options={[
                    { value: "open", label: "Open" },
                    { value: "closed", label: "Closed" },
                    { value: "all", label: "All" },
                  ]}
                  onChange={(next: "open" | "closed" | "all") => {
                    setStateFilter(next);
                    refresh(repo, next);
                  }}
                />
              </Row>
              {filtered.length === 0 ? (
                <EmptyState
                  icon="circle-dot"
                  title="No issues found"
                  description={repo ? `No ${stateFilter} issues in ${repo}.` : "Open a GitHub project to load issues."}
                />
              ) : (
                <VirtualList>
                  {filtered.map((issue) => (
                    <ListRow
                      key={issue.id}
                      title={`#${issue.number} ${issue.title}`}
                      subtitle={`@${issue.user?.login ?? "unknown"} · ${issue.comments} comments`}
                      selected={selected?.id === issue.id}
                      trailing={<Badge label={issue.state} tone={issue.state === "open" ? "success" : "muted"} />}
                      onClick={() => setSelected(issue)}
                    />
                  ))}
                </VirtualList>
              )}
            </Column>
          }
          right={
            selected ? (
              <Scroll>
                <Column gap={3} padding={4}>
                  <Row justify="between" gap={2}>
                    <Text text={`#${selected.number} ${selected.title}`} size="lg" weight="semibold" />
                    <Button
                      label="Start Thread"
                      variant="primary"
                      icon="sparkles"
                      onClick={() => startWork(selected)}
                    />
                  </Row>
                  {linked.length > 0 && (
                    <Row gap={2} wrap>
                      {linked.map((l: any) => (
                        <Button
                          key={l.sessionId}
                          label={`Thread ${String(l.sessionId).slice(0, 8)}`}
                          onClick={() => micro.harness.threads.focus(l.sessionId)}
                        />
                      ))}
                    </Row>
                  )}
                  <Markdown text={selected.body || "_No description provided._"} />
                  {comments.map((c) => (
                    <Column key={c.id} gap={1} padding={2}>
                      <Text text={`@${c.user?.login ?? "unknown"}`} size="sm" weight="semibold" tone="muted" />
                      <Markdown text={c.body} />
                    </Column>
                  ))}
                  <MarkdownComposer
                    value={draftComment}
                    placeholder="Add a comment…"
                    submitLabel="Comment"
                    onChange={(v: string) => setDraftComment(v)}
                    onSubmit={async (body: string) => {
                      if (!body.trim() || !repo) return;
                      setError(null);
                      try {
                        const created = await client.createComment(repo, selected.number, body);
                        setComments((prev) => [...prev, created]);
                        setDraftComment("");
                      } catch (err) {
                        setError(err instanceof Error ? err.message : String(err));
                      }
                    }}
                  />
                </Column>
              </Scroll>
            ) : (
              <EmptyState icon="circle-dot" title="Select an issue" description="Pick an issue from the list to inspect it." />
            )
          }
        />
      </Page>
    );
  }

  function IssueContextSurface({ props }: { props?: { repo?: string; number?: number; sessionId?: string } }) {
    const [issue, setIssue] = useState<GitHubIssue | null>(null);
    const [comments, setComments] = useState<GitHubComment[]>([]);
    const [error, setError] = useState<string | null>(null);
    const [loading, setLoading] = useState(false);

    useEffect(() => {
      let cancelled = false;
      (async () => {
        setLoading(true);
        setError(null);
        try {
          let targetRepo = props?.repo;
          let targetNumber = props?.number;
          if ((!targetRepo || !targetNumber) && props?.sessionId) {
            const links = await micro.harness.links.forSession?.(props.sessionId);
            const match = Array.isArray(links)
              ? links.find((l: any) => l.kind === "github_issue" && typeof l.key === "string")
              : null;
            if (match) {
              const [parsedRepo, parsedNum] = match.key.split("#");
              targetRepo = targetRepo || parsedRepo;
              targetNumber = targetNumber || Number(parsedNum);
            }
          }
          if (!targetRepo || !targetNumber) {
            if (!cancelled) {
              setIssue(null);
              setComments([]);
            }
            return;
          }
          const [fetchedIssue, fetchedComments] = await Promise.all([
            client.getIssue(targetRepo, targetNumber),
            client.listComments(targetRepo, targetNumber),
          ]);
          if (!cancelled) {
            setIssue(fetchedIssue);
            setComments(fetchedComments);
          }
        } catch (err) {
          if (!cancelled) {
            setError(err instanceof Error ? err.message : String(err));
          }
        } finally {
          if (!cancelled) setLoading(false);
        }
      })();
      return () => {
        cancelled = true;
      };
    }, [props?.repo, props?.number, props?.sessionId]);

    if (error) {
      return (
        <Column padding={3}>
          <Alert tone="danger" title="Failed to load linked issue" description={error} />
        </Column>
      );
    }

    if (loading && !issue) {
      return (
        <Column padding={3}>
          <Text text="Loading linked issue…" tone="muted" />
        </Column>
      );
    }

    if (!issue) {
      return (
        <EmptyState
          icon="circle-dot"
          title="No linked issue"
          description="Link a GitHub issue to this thread to inspect its context here."
        />
      );
    }

    return (
      <Scroll>
        <Column gap={3} padding={3}>
          <Row justify="between" gap={2}>
            <Text text={`#${issue.number} ${issue.title}`} size="md" weight="semibold" />
            <Badge label={issue.state} tone={issue.state === "open" ? "success" : "muted"} />
          </Row>
          <Markdown text={issue.body || "_No description provided._"} />
          {comments.map((c) => (
            <Column key={c.id} gap={1} padding={2}>
              <Text text={`@${c.user?.login ?? "unknown"}`} size="sm" weight="semibold" tone="muted" />
              <Markdown text={c.body} />
            </Column>
          ))}
        </Column>
      </Scroll>
    );
  }

  micro.gui.registerPage("issues", IssuesPage);
  micro.gui.registerSurface("issue-context", IssueContextSurface);
}
