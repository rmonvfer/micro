"""Write a demo workspace for the desktop app: projects, threads, sessions and settings.

Usage: make_demo.py <directory> <dark|light> [theme-family]
The directory becomes the app's HOME for a scripted run (see shoot.sh).
"""

import json
import os
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(sys.argv[1]).resolve()
MODE = sys.argv[2]
FAMILY = sys.argv[3] if len(sys.argv) > 3 else "T3 Code"
NOW = int(time.time() * 1000)
MINUTE = 60_000
HOUR = 60 * MINUTE
DAY = 24 * HOUR

SESSIONS = ROOT / "sessions"
CONFIG = ROOT / "config" / "harness"
STOREFRONT = ROOT / "storefront"
MOBILE = ROOT / "mobile-app"
INFRA = ROOT / "infra"

TOTAL_BEFORE = """import { fetchDiscount } from "./discounts";
import type { Cart } from "../cart/types";

export async function orderTotal(cart: Cart): Promise<number> {
  const subtotal = cart.lines.reduce((sum, line) => sum + line.price * line.quantity, 0);
  let discount = 0;
  fetchDiscount(cart.code).then((value) => {
    discount = value;
  });
  return Math.max(0, subtotal - discount);
}
"""

TOTAL_AFTER = """import { fetchDiscount } from "./discounts";
import type { Cart } from "../cart/types";

export async function orderTotal(cart: Cart): Promise<number> {
  const subtotal = cart.lines.reduce((sum, line) => sum + line.price * line.quantity, 0);
  const discount = cart.code ? await fetchDiscount(cart.code) : 0;
  return Math.max(0, subtotal - discount);
}
"""

TEST_AFTER = """import { expect, test } from "bun:test";
import { orderTotal } from "./total";
import { slowDiscounts } from "../testing/discounts";

test("applies a discount that resolves late", async () => {
  slowDiscounts({ SPRING: 15 }, 40);
  const total = await orderTotal({ code: "SPRING", lines: [{ price: 60, quantity: 2 }] });
  expect(total).toBe(105);
});

test("charges the subtotal without a code", async () => {
  const total = await orderTotal({ lines: [{ price: 20, quantity: 3 }] });
  expect(total).toBe(60);
});
"""

SUMMARY_BEFORE = """export function Summary({ total }: { total: number }) {
  return <output className="summary">{total}</output>;
}
"""

SUMMARY_AFTER = """import { formatMoney } from "../money";

export function Summary({ total, pending }: { total: number; pending: boolean }) {
  return (
    <output className="summary" aria-busy={pending}>
      {pending ? "Calculating" : formatMoney(total)}
    </output>
  );
}
"""


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)


def git(repo: Path, *args: str) -> None:
    subprocess.run(
        ["git", "-c", "user.name=Demo", "-c", "user.email=demo@example.com", "-c", "commit.gpgsign=false", *args],
        cwd=repo, check=True, capture_output=True,
    )


def make_storefront() -> None:
    files = {
        "package.json": '{\n  "name": "storefront",\n  "scripts": { "dev": "bun run src/server.ts", "test": "bun test" }\n}\n',
        "README.md": "# Storefront\n\nThe shop: catalogue, cart and checkout.\n",
        "AGENTS.md": "# Storefront\n\n- Use bun, never npm.\n- Every fix ships with a test.\n- Money is integer cents.\n",
        "t3.json": '{"scripts":[{"name":"dev","command":"bun run dev"},{"name":"test","command":"bun test"}]}\n',
        "src/server.ts": 'import { serve } from "bun";\nimport { routes } from "./routes";\n\nserve({ port: 3000, routes });\n',
        "src/routes.ts": 'import { checkout } from "./checkout/handler";\n\nexport const routes = { "/checkout": checkout };\n',
        "src/money.ts": 'export function formatMoney(cents: number): string {\n  return (cents / 100).toFixed(2);\n}\n',
        "src/cart/types.ts": "export interface Line {\n  price: number;\n  quantity: number;\n}\n\nexport interface Cart {\n  code?: string;\n  lines: Line[];\n}\n",
        "src/cart/store.ts": 'import type { Cart } from "./types";\n\nexport const carts = new Map<string, Cart>();\n',
        "src/checkout/discounts.ts": "export async function fetchDiscount(code: string): Promise<number> {\n  const response = await fetch(`/api/discounts/${code}`);\n  return (await response.json()).amount;\n}\n",
        "src/checkout/handler.ts": 'import { orderTotal } from "./total";\nimport { carts } from "../cart/store";\n\nexport async function checkout(request: Request) {\n  const cart = carts.get(new URL(request.url).searchParams.get("cart") ?? "");\n  return Response.json({ total: cart ? await orderTotal(cart) : 0 });\n}\n',
        "src/checkout/total.ts": TOTAL_BEFORE,
        "src/checkout/total.test.ts": 'import { expect, test } from "bun:test";\nimport { orderTotal } from "./total";\n\ntest("charges the subtotal without a code", async () => {\n  const total = await orderTotal({ lines: [{ price: 20, quantity: 3 }] });\n  expect(total).toBe(60);\n});\n',
        "src/checkout/Summary.tsx": SUMMARY_BEFORE,
        "src/testing/discounts.ts": "export function slowDiscounts(table: Record<string, number>, delay: number) {\n  globalThis.fetch = async (url) => {\n    await new Promise((done) => setTimeout(done, delay));\n    return Response.json({ amount: table[String(url).split(\"/\").pop() ?? \"\"] ?? 0 });\n  };\n}\n",
        "check.sh": "#!/bin/sh\nprintf 'bun test v1.3.2\\n\\n'\nprintf 'src/checkout/total.test.ts:\\n'\nprintf '\\033[32m✓\\033[0m applies a discount that resolves late \\033[2m[41.20ms]\\033[0m\\n'\nprintf '\\033[32m✓\\033[0m charges the subtotal without a code \\033[2m[0.31ms]\\033[0m\\n\\n'\nprintf 'src/cart/store.test.ts:\\n'\nprintf '\\033[32m✓\\033[0m keeps carts apart \\033[2m[0.12ms]\\033[0m\\n'\nprintf '\\033[32m✓\\033[0m merges a guest cart on sign in \\033[2m[0.48ms]\\033[0m\\n\\n'\nprintf ' \\033[32m4 pass\\033[0m\\n \\033[2m0 fail\\033[0m\\n 9 expect() calls\\nRan 4 tests across 2 files. \\033[2m[212.00ms]\\033[0m\\n'\n",
    }
    for name, text in files.items():
        write(STOREFRONT / name, text)
    os.chmod(STOREFRONT / "check.sh", 0o755)
    git(STOREFRONT, "init", "-q", "-b", "main")
    git(STOREFRONT, "add", "-A")
    git(STOREFRONT, "commit", "-q", "-m", "Shop with cart and checkout")
    git(STOREFRONT, "worktree", "add", "-q", "-b", "harness/apple-pay", str(ROOT / "storefront-apple-pay"))
    write(STOREFRONT / "src/checkout/total.ts", TOTAL_AFTER)
    write(STOREFRONT / "src/checkout/total.test.ts", TEST_AFTER)
    write(STOREFRONT / "src/checkout/Summary.tsx", SUMMARY_AFTER)


class Session:
    """One session log, written line by line with each entry chained to the one before."""

    def __init__(self, session_id: str, workspace: Path, provider: str, model: str, title: str, start: int):
        self.id = session_id
        self.workspace = workspace
        self.provider = provider
        self.model = model
        self.title = title
        self.clock = start
        self.created = start
        self.lines: list[dict] = []
        self.calls = 0
        self.messages = 0
        self.parent: str | None = None

    def _add(self, body: dict, step: int = 4000) -> str:
        self.clock += step
        entry = {"id": str(len(self.lines) + 1), "parent_id": self.parent, "timestamp": self.clock, **body}
        self.lines.append(entry)
        self.parent = entry["id"]
        return entry["id"]

    def switch(self, provider: str, model: str) -> None:
        self.provider, self.model = provider, model

    def user(self, text: str, gap: int = 2 * MINUTE) -> None:
        self.messages += 1
        self._add({"message": {"role": "user", "content": [{"type": "text", "text": text}], "timestamp": self.clock + gap}}, gap)

    def assistant(self, *, text: str = "", thinking: str = "", calls: list[tuple[str, dict, str, bool]] | None = None,
                  tokens: tuple[int, int, int] = (9000, 400, 42000)) -> list[str]:
        """Append an assistant message and the results of its tool calls. Returns the call ids."""
        self.messages += 1
        content: list[dict] = []
        if thinking:
            content.append({"type": "thinking", "thinking": thinking})
        if text:
            content.append({"type": "text", "text": text})
        ids = []
        for name, arguments, _, _ in calls or []:
            self.calls += 1
            ids.append(f"call_{self.id}_{self.calls}")
            content.append({"type": "tool_call", "id": ids[-1], "name": name, "arguments": arguments})
        self._add({"message": {
            "role": "assistant", "content": content, "provider": self.provider, "model": self.model,
            "usage": {"input": tokens[0], "output": tokens[1], "cache_read": tokens[2], "cache_write": 0},
            "stop_reason": "tool_use" if calls else "stop", "timestamp": self.clock + 4000,
        }})
        for call_id, (name, _, result, failed) in zip(ids, calls or []):
            self._add({"message": {
                "role": "tool_result", "tool_call_id": call_id, "tool_name": name,
                "content": [{"type": "text", "text": result}], "is_error": failed, "timestamp": self.clock + 3000,
            }}, 3000)
        return ids

    def custom(self, kind: str, data: dict) -> None:
        """Attach a record to the latest message. Records are not part of the message chain."""
        attached_to = self.parent
        self._add({"custom_type": kind, "data": data}, 500)
        self.parent = attached_to

    def worked(self, seconds: int) -> None:
        self.custom("thread_activity", {"type": "worked", "seconds": seconds})

    def save(self, parent: str | None = None) -> None:
        log = SESSIONS / f"{self.id}.jsonl"
        log.write_text("".join(json.dumps(line) + "\n" for line in self.lines))
        meta = {"v": 1, "id": self.id, "created_at": self.created, "updated_at": self.clock,
                "workspace": str(self.workspace), "model_id": f"{self.provider}/{self.model}",
                "title": self.title, "named": True, "message_count": self.messages}
        if parent:
            meta["parent"] = parent
        stamp = self.clock / 1000
        os.utime(log, (stamp, stamp))
        meta_path = SESSIONS / f"{self.id}.meta.json"
        meta_path.write_text(json.dumps(meta))
        os.utime(meta_path, (stamp, stamp))


def numbered(text: str) -> str:
    return "\n".join(f"{index:>6}\t{line}" for index, line in enumerate(text.splitlines(), 1))


def checkout_thread() -> Session:
    s = Session("checkout", STOREFRONT, "openai-codex", "gpt-5.6-sol", "Fix the flaky checkout test", NOW - 50 * MINUTE)
    s.user("The checkout test fails about one run in five on CI. Find out why and fix it. Don't just retry it.")
    s.assistant(
        thinking="A test that fails one run in five is usually a race. The total depends on a discount lookup, so I will read how the total is computed before I run anything.",
        text="I'll start with how the total is computed.",
        calls=[
            ("grep", {"pattern": "fetchDiscount", "path": "src"}, "src/checkout/discounts.ts:1:export async function fetchDiscount(code: string): Promise<number> {\nsrc/checkout/total.ts:1:import { fetchDiscount } from \"./discounts\";\nsrc/checkout/total.ts:7:  fetchDiscount(cart.code).then((value) => {", False),
            ("read", {"path": "src/checkout/total.ts"}, numbered(TOTAL_BEFORE), False),
        ], tokens=(6200, 310, 0))
    s.assistant(
        text="Found it. `orderTotal` starts the discount request and returns before it resolves, so the total only includes the discount when the request happens to win.",
        calls=[
            ("update_plan", {"plan": [
                {"step": "Reproduce the race with a slow discount lookup", "status": "in_progress"},
                {"step": "Wait for the discount before computing the total", "status": "pending"},
                {"step": "Add a regression test and run the suite 20 times", "status": "pending"},
            ]}, "", False),
            ("bash", {"command": "bun test src/checkout --rerun-each 20"}, "exit code 1\nbun test v1.3.2\n\nsrc/checkout/total.test.ts:\n✗ applies a discount that resolves late [41.87ms]\n  expected 105, received 120\n\n 16 pass\n 4 fail\nRan 20 tests across 1 file. [1.92s]", True),
        ], tokens=(7400, 420, 6100))
    s.assistant(
        calls=[
            ("edit", {"path": "src/checkout/total.ts",
                      "old_string": "  let discount = 0;\n  fetchDiscount(cart.code).then((value) => {\n    discount = value;\n  });",
                      "new_string": "  const discount = cart.code ? await fetchDiscount(cart.code) : 0;"}, "Edited src/checkout/total.ts", False),
            ("write", {"path": "src/checkout/total.test.ts", "content": TEST_AFTER}, "Wrote src/checkout/total.test.ts", False),
            ("bash", {"command": "bun test src/checkout --rerun-each 20"}, "bun test v1.3.2\n\nsrc/checkout/total.test.ts:\n✓ applies a discount that resolves late [41.20ms]\n✓ charges the subtotal without a code [0.31ms]\n\n 40 pass\n 0 fail\nRan 40 tests across 1 file. [2.04s]", False),
            ("update_plan", {"plan": [
                {"step": "Reproduce the race with a slow discount lookup", "status": "completed"},
                {"step": "Wait for the discount before computing the total", "status": "completed"},
                {"step": "Add a regression test and run the suite 20 times", "status": "completed"},
            ]}, "", False),
        ], tokens=(8800, 960, 13400))
    s.assistant(text=(
        "The test was flaky because the total raced the discount lookup.\n\n"
        "| | Before | After |\n| --- | --- | --- |\n"
        "| Discount | Fire and forget | Awaited |\n"
        "| No code | Requested anyway | Skipped |\n"
        "| 20 runs | 16 pass, 4 fail | 40 pass, 0 fail |\n\n"
        "The fix is one line in `src/checkout/total.ts`:\n\n"
        "```ts\nconst discount = cart.code ? await fetchDiscount(cart.code) : 0;\n```\n\n"
        "I also added a regression test that makes the lookup slow on purpose."), tokens=(9300, 380, 21800))
    s.worked(94)

    s.user("Nice. Have Grok check whether anything else in the repo has the same fire-and-forget pattern.")
    ids = s.assistant(
        text="I'll hand the search to a subagent on Grok and keep this thread on the fix.",
        calls=[("subagent", {"task": "Search the repository for promises that are started and not awaited where the result is used afterwards. Report file, line and whether it can change behaviour."},
                "Two more places:\n\n1. `src/checkout/Summary.tsx:2` renders the total before it is known. Behaviour: shows a stale number for one frame.\n2. `src/cart/store.ts` is synchronous today, so it is fine.\n\nI changed `Summary` to take a `pending` flag and format the amount.", False)],
        tokens=(9900, 240, 30100))
    s.custom("child_agent_run", {
        "session_id": "checkout-scout", "parent_session_id": "checkout", "tool_call_id": ids[0],
        "task": "Find other promises that are started and not awaited", "model": "grok-4.7", "provider": "xai",
        "thinking": "high", "started_at": s.clock - 70_000, "finished_at": s.clock, "status": "completed", "error": None})
    s.assistant(text="Grok found one more: `Summary.tsx` showed the total before it was known. It now takes a `pending` flag. `cart/store.ts` is synchronous and fine.", tokens=(10400, 210, 31200))
    s.worked(71)

    s.switch("google", "gemini-4-argon")
    s.user("Second opinion on the fix before I merge?")
    s.assistant(
        thinking="I am reviewing someone else's change, so I will read the diff and the test rather than the summary.",
        calls=[
            ("bash", {"command": "git diff --stat"}, " src/checkout/Summary.tsx    | 10 ++++++++--\n src/checkout/total.test.ts | 11 +++++++++--\n src/checkout/total.ts      |  5 +----\n 3 files changed, 18 insertions(+), 8 deletions(-)", False),
            ("read", {"path": "src/checkout/total.test.ts"}, numbered(TEST_AFTER), False),
        ], tokens=(15200, 280, 0))
    s.assistant(text=(
        "The fix is right and I'd merge it. Two notes:\n\n"
        "- **Good:** the test delays the lookup by 40 ms, so it fails on the old code every time instead of one run in five.\n"
        "- **Worth a follow-up:** `fetchDiscount` has no timeout. A hung discount service now hangs checkout, where before it silently dropped the discount.\n\n"
        "Neither blocks the merge."), tokens=(16100, 330, 14800))
    s.worked(38)
    return s


def scout_thread() -> Session:
    s = Session("checkout-scout", STOREFRONT, "xai", "grok-4.7", "Find other promises that are started and not awaited", NOW - 22 * MINUTE)
    s.user("Search the repository for promises that are started and not awaited where the result is used afterwards.")
    s.custom("child_agent_session", {
        "session_id": "checkout-scout", "parent_session_id": "checkout", "tool_call_id": "call_checkout_8",
        "task": "Find other promises that are started and not awaited", "model": "grok-4.7", "provider": "xai",
        "thinking": "high", "started_at": NOW - 22 * MINUTE, "finished_at": NOW - 21 * MINUTE, "status": "completed", "error": None})
    s.assistant(calls=[
        ("grep", {"pattern": "\\.then\\(", "path": "src"}, "src/checkout/Summary.tsx:2:  orderTotal(cart).then(setTotal);", False),
        ("read", {"path": "src/checkout/Summary.tsx"}, numbered(SUMMARY_BEFORE), False),
        ("write", {"path": "src/checkout/Summary.tsx", "content": SUMMARY_AFTER}, "Wrote src/checkout/Summary.tsx", False),
    ], tokens=(5100, 520, 0))
    s.assistant(text="Two places checked, one changed: `Summary.tsx` now takes a `pending` flag.", tokens=(5900, 120, 4800))
    return s


def short_thread(session_id: str, workspace: Path, provider: str, model: str, title: str, age: int,
                 prompt: str, answer: str, calls: list | None = None, tokens=(11000, 600, 38000)) -> Session:
    s = Session(session_id, workspace, provider, model, title, NOW - age)
    s.user(prompt)
    if calls:
        s.assistant(calls=calls, tokens=tokens)
    s.assistant(text=answer, tokens=tokens)
    s.worked(60)
    return s


def thread(key: str, project: Path, session: Session, *, pinned=False, unread=False, settled=False,
           color=None, worktree=None, thinking="high", details_hidden=False) -> dict:
    state = {
        "key": key, "title": session.title, "session_id": session.id, "unread": unread,
        "model": [session.provider, session.model], "thinking": thinking, "details_hidden": details_hidden,
        "transcript_mode": os.environ.get("DEMO_TRANSCRIPT", "auto"), "chat": False, "created_at": session.created, "updated_at": session.clock,
    }
    if worktree:
        state["worktree"] = worktree
    return {"type": "thread", "project": str(project),
            "style": {"name": None, "color": color, "icon": None, "pinned": pinned, "settled": settled},
            "state": state}


def main() -> None:
    for directory in (SESSIONS, CONFIG, MOBILE / "ios", INFRA / "terraform"):
        directory.mkdir(parents=True, exist_ok=True)
    write(MOBILE / "README.md", "# Mobile app\n")
    write(INFRA / "README.md", "# Infrastructure\n")
    write(ROOT / "test-shell", "#!/bin/sh\nexport PS1='storefront $ '\nexec /bin/sh -i\n")
    os.chmod(ROOT / "test-shell", 0o700)
    make_storefront()

    checkout = checkout_thread()
    scout = scout_thread()
    apple = short_thread(
        "apple-pay", ROOT / "storefront-apple-pay", "anthropic", "claude-opus-5-5", "Add an Apple Pay button", 3 * HOUR,
        "Add Apple Pay to checkout behind the `wallets` flag.",
        "Apple Pay is in behind `wallets`. The button renders only where `ApplePaySession.canMakePayments()` is true, and the merchant session is created on the server.",
        [("write", {"path": "src/checkout/ApplePay.tsx", "content": "export function ApplePay() {\n  return <apple-pay-button buttonstyle=\"black\" type=\"buy\" />;\n}\n"}, "Wrote src/checkout/ApplePay.tsx", False)])
    plan = ("# Move the cart to server actions\n\n"
            "1. Add `addLine`, `removeLine` and `setQuantity` as server actions in `src/cart/actions.ts`.\n"
            "2. Point the cart form at the actions and delete the three API routes.\n"
            "3. Keep the guest-cart merge on the client until sign-in is ported.\n"
            "4. Cover each action with a test that runs against the in-memory store.\n\n"
            "**Risk:** the mini cart in the header reads the old route. It moves in step 2.")
    cart = Session("cart-actions", STOREFRONT, "xai", "grok-4.7", "Move the cart to server actions", NOW - 5 * HOUR)
    cart.user("Plan moving the cart mutations to server actions. Don't change code yet.")
    cart.assistant(
        thinking="Three mutations exist today. I will list who calls them before proposing an order.",
        calls=[
            ("grep", {"pattern": "carts\\.(set|delete)", "path": "src"}, "src/cart/store.ts:3:export const carts = new Map<string, Cart>();\nsrc/routes.ts:4:  \"/cart/add\": addLine,\nsrc/routes.ts:5:  \"/cart/remove\": removeLine,\nsrc/routes.ts:6:  \"/cart/quantity\": setQuantity,", False),
            ("read", {"path": "src/cart/store.ts"}, numbered('import type { Cart } from "./types";\n\nexport const carts = new Map<string, Cart>();\n'), False),
            ("propose_plan", {"markdown": plan}, json.dumps({"proposed_plan": plan}), False),
        ], tokens=(12400, 700, 0))
    cart.assistant(text="Three mutations move: add, remove and set quantity. The guest-cart merge stays where it is until sign-in is ported. Say go and I'll start with step 1.", tokens=(13100, 180, 12000))
    cart.worked(52)
    bun = short_thread(
        "bun-upgrade", STOREFRONT, "openai-codex", "gpt-5.5", "Upgrade to Bun 1.3", 2 * DAY,
        "Upgrade to Bun 1.3 and fix what breaks.", "Upgraded. One test relied on the old `Bun.serve` route order and is fixed.")
    dark = short_thread(
        "dark-mode", MOBILE, "github-copilot", "claude-opus-5.5", "Dark mode for the settings screen", 80 * MINUTE,
        "The settings screen ignores dark mode. Fix it and check it in the simulator.",
        "Settings now follows the system appearance. I checked light and dark on the iPhone 18 Pro simulator.")
    crash = short_thread(
        "cold-start", MOBILE, "google", "gemini-3.8-flash", "Crash on cold start on iOS 26", DAY,
        "Users on iOS 26 crash on cold start. Here is the trace.", "The crash is a nil scene delegate when the app is launched from a notification. Guarded, with a test.")
    certs = short_thread(
        "certs", INFRA, "anthropic", "claude-sonnet-5-5", "Rotate the staging certificates", 6 * HOUR,
        "Rotate the staging certificates and tell me what else expires this quarter.",
        "Staging is rotated. Two more expire this quarter: the metrics gateway on 14 February and the mail relay on 3 March.")
    deps = short_thread(
        "deps", STOREFRONT, "openai-codex", "gpt-5.6-sol", "Check for dependency updates", 14 * HOUR,
        "Check for dependency updates and open a pull request for the safe ones.",
        "Four patch updates are in one pull request. `zod` has a major version waiting and needs a person.")
    costs = short_thread(
        "costs", INFRA, "xai", "grok-code-fast-1", "Why did the build minutes double?", 3 * DAY,
        "Build minutes doubled last week. Why?", "The cache key started including the commit SHA, so every build was cold. Reverted to the lockfile hash.")
    for session in (checkout, apple, cart, bun, dark, crash, certs, deps, costs):
        session.save()
    # Earlier work that has left the sidebar still counts on the usage page.
    earlier = [
        ("openai-codex", "gpt-5.6-sol", 1, 410), ("anthropic", "claude-opus-5-5", 1, 260), ("xai", "grok-4.7", 2, 380),
        ("google", "gemini-4-argon", 2, 150), ("openai-codex", "gpt-5.6-sol", 3, 520), ("github-copilot", "claude-opus-5.5", 3, 190),
        ("xai", "grok-code-fast-1", 4, 610), ("anthropic", "claude-sonnet-5-5", 4, 330), ("google", "gemini-3.8-flash", 5, 700),
        ("openai-codex", "gpt-5.5", 5, 240), ("anthropic", "claude-opus-5-5", 6, 300), ("xai", "grok-4.7", 6, 450),
    ]
    for index, (provider, model, days, thousands) in enumerate(earlier):
        short_thread(f"earlier-{index}", STOREFRONT, provider, model, "Earlier work", days * DAY + index * 20 * MINUTE,
                     "Earlier work.", "Done.", tokens=(thousands * 300, thousands * 12, thousands * 700)).save()
    scout.save(parent="checkout")

    worktree = {"path": str(ROOT / "storefront-apple-pay"), "branch": "harness/apple-pay", "base": "main", "repository": str(STOREFRONT)}
    state = {
        "recent_projects": [str(STOREFRONT), str(MOBILE), str(INFRA)],
        "active_thread": "checkout", "sidebar_open": True, "sidebar_width": 272,
        "pinned_projects": [], "collapsed_projects": [], "sidebar_project_scope": [], "settled_expanded": False,
        "entries": [
            thread("checkout", STOREFRONT, checkout, pinned=True),
            thread("apple-pay", STOREFRONT, apple, worktree=worktree, color="green"),
            thread("cart-actions", STOREFRONT, cart, unread=True),
            thread("deps", STOREFRONT, deps),
            thread("bun-upgrade", STOREFRONT, bun, settled=True),
            thread("dark-mode", MOBILE, dark, unread=True, color="blue"),
            thread("cold-start", MOBILE, crash),
            thread("certs", INFRA, certs),
            thread("costs", INFRA, costs),
        ],
        "thread_panels": {},
        "project_conversations": {},
    }
    if os.environ.get("DEMO_SPLIT"):
        state["project_conversations"][str(STOREFRONT)] = {"split": True, "focused": 0, "panels": [
            {"tabs": ["checkout"], "selected": "checkout"}, {"tabs": ["cart-actions"], "selected": "cart-actions"}]}
    write(SESSIONS / "harness-state.json", json.dumps(state))
    write(CONFIG / "automations.json", json.dumps([
        {"id": "deps", "name": "Check for dependency updates", "project": str(STOREFRONT),
         "prompt": "Check for dependency updates and open a pull request for the safe ones.",
         "schedule": {"kind": "weekdays", "time": {"hour": 8, "minute": 0}}, "enabled": True,
         "last_run": NOW - 14 * HOUR, "last_thread_key": "deps", "edited_at": NOW - 9 * DAY},
        {"id": "certs", "name": "Report expiring certificates", "project": str(INFRA),
         "prompt": "List certificates that expire in the next 30 days.",
         "schedule": {"kind": "weekly", "day": "monday", "time": {"hour": 9, "minute": 30}}, "enabled": True,
         "last_run": NOW - 4 * DAY, "edited_at": NOW - 20 * DAY},
    ]))
    write(CONFIG / "settings.json", json.dumps({
        "theme": f"{FAMILY} {'Dark' if MODE == 'dark' else 'Light'}",
        "theme_preferences": {"mode": MODE, "light": f"{FAMILY} Light", "dark": f"{FAMILY} Dark"},
        "shell_integration": False, "live_models": False, "ui_font_size": 14, "density": "default",
        "panel_animation_duration_ms": 0, "restore_session": True, "notifications": False,
        "sidebar_project_folders": True, "sidebar_multiline_folder_rows": True, "sidebar_usage": True,
        "usage_window_days": 7,
    } | json.loads(os.environ.get("DEMO_SETTINGS", "{}"))))


main()
