export interface GitHubIssue {
  id: number;
  number: number;
  title: string;
  state: "open" | "closed";
  body: string | null;
  html_url: string;
  user?: { login: string };
  labels: Array<{ name: string; color?: string }>;
  comments: number;
  updated_at: string;
}

export interface GitHubComment {
  id: number;
  body: string;
  user?: { login: string };
  created_at: string;
}

const BASE_HEADERS: Record<string, string> = {
  Accept: "application/vnd.github+json",
  "X-GitHub-Api-Version": "2022-11-28",
  "User-Agent": "micro-github-issues-plugin",
};

export class GitHubClient {
  constructor(private readonly micro: any) {}

  async listIssues(repo: string, state: "open" | "closed" | "all" = "open"): Promise<GitHubIssue[]> {
    const res = await this.micro.fetch(
      `https://api.github.com/repos/${repo}/issues?state=${state}&per_page=50`,
      { auth: "github", headers: BASE_HEADERS },
    );
    if (!res.ok) {
      throw new Error(`GitHub API error (${res.status}): ${await res.text()}`);
    }
    const items = (await res.json()) as Array<GitHubIssue & { pull_request?: unknown }>;
    return items.filter((item) => !item.pull_request);
  }

  async getIssue(repo: string, number: number): Promise<GitHubIssue> {
    const res = await this.micro.fetch(
      `https://api.github.com/repos/${repo}/issues/${number}`,
      { auth: "github", headers: BASE_HEADERS },
    );
    if (!res.ok) {
      throw new Error(`GitHub API error (${res.status})`);
    }
    return (await res.json()) as GitHubIssue;
  }

  async listComments(repo: string, number: number): Promise<GitHubComment[]> {
    const res = await this.micro.fetch(
      `https://api.github.com/repos/${repo}/issues/${number}/comments`,
      { auth: "github", headers: BASE_HEADERS },
    );
    if (!res.ok) {
      return [];
    }
    return (await res.json()) as GitHubComment[];
  }

  async createComment(repo: string, number: number, body: string): Promise<GitHubComment> {
    const res = await this.micro.fetch(
      `https://api.github.com/repos/${repo}/issues/${number}/comments`,
      {
        method: "POST",
        auth: "github",
        headers: {
          ...BASE_HEADERS,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({ body }),
      },
    );
    if (!res.ok) {
      throw new Error(`Failed to post comment (${res.status})`);
    }
    return (await res.json()) as GitHubComment;
  }
}
