import { GitHubClient } from "./github-client.ts";

export default function register(micro: any) {
  const client = new GitHubClient(micro);

  micro.registerTool({
    name: "github_list_issues",
    description: "List GitHub issues for an owner/repo repository.",
    parameters: {
      type: "object",
      properties: {
        repo: { type: "string", description: "Repository in owner/name format" },
        state: { type: "string", enum: ["open", "closed", "all"] },
      },
      required: ["repo"],
    },
    async execute(_id: string, params: { repo: string; state?: "open" | "closed" | "all" }) {
      const issues = await client.listIssues(params.repo, params.state ?? "open");
      return {
        content: [
          {
            type: "text",
            text: issues
              .map((i) => `#${i.number} [${i.state}] ${i.title}`)
              .join("\n") || "No matching issues.",
          },
        ],
        details: { repo: params.repo, count: issues.length },
      };
    },
  });

  micro.registerTool({
    name: "github_get_issue",
    description: "Fetch a GitHub issue and its comments.",
    parameters: {
      type: "object",
      properties: {
        repo: { type: "string" },
        number: { type: "number" },
      },
      required: ["repo", "number"],
    },
    async execute(_id: string, params: { repo: string; number: number }) {
      const [issue, comments] = await Promise.all([
        client.getIssue(params.repo, params.number),
        client.listComments(params.repo, params.number),
      ]);
      const summary = [
        `#${issue.number}: ${issue.title} (${issue.state})`,
        issue.html_url,
        "",
        issue.body ?? "",
        "",
        ...comments.map((c) => `--- @${c.user?.login ?? "unknown"} ---\n${c.body}`),
      ].join("\n");
      return {
        content: [{ type: "text", text: summary }],
        details: { repo: params.repo, number: issue.number },
      };
    },
  });

  micro.registerTool({
    name: "github_link_issue_to_session",
    description: "Link a GitHub issue to the current micro session.",
    parameters: {
      type: "object",
      properties: {
        repo: { type: "string" },
        number: { type: "number" },
        title: { type: "string" },
        url: { type: "string" },
      },
      required: ["repo", "number"],
    },
    async execute(
      _id: string,
      params: { repo: string; number: number; title?: string; url?: string },
      _signal: AbortSignal,
      _onUpdate: unknown,
      ctx: any,
    ) {
      const sessionId = ctx?.sessionId;
      if (!sessionId) {
        return { content: [{ type: "text", text: "No active session to link." }], isError: true };
      }
      const key = `${params.repo}#${params.number}`;
      await micro.harness.links.link(sessionId, {
        kind: "github_issue",
        key,
        displayKey: `#${params.number}`,
        title: params.title ?? `Issue #${params.number}`,
        url: params.url,
      });
      return {
        content: [{ type: "text", text: `Linked ${key} to session ${sessionId}.` }],
      };
    },
  });

  micro.registerCommand("issues", {
    description: "List open GitHub issues for the current or configured repository",
    async handler(args: string, ctx: any) {
      const repo = args.trim() || (await micro.settings.get("defaultRepo"));
      if (!repo) {
        ctx.ui?.notify?.("Specify a repo: /issues owner/name", "warning");
        return;
      }
      const issues = await client.listIssues(repo, "open");
      const preview = issues
        .slice(0, 10)
        .map((i) => `#${i.number} ${i.title}`)
        .join("\n");
      ctx.ui?.notify?.(preview || "No open issues.", "info");
    },
  });
}
