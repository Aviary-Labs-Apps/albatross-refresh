// Cloudflare Worker relay that validates bug reports, feature requests, and
// feedback from Albatross Refresh Control and creates GitHub issues using a
// repo-scoped secret token (env.GITHUB_TOKEN).

const MAX_BODY_BYTES = 16_384;
const MIN_TITLE_LEN = 3;
const MAX_TITLE_LEN = 120;
const MIN_DESCRIPTION_LEN = 10;
const MAX_DESCRIPTION_LEN = 6_000;
const MAX_DIAGNOSTICS_LEN = 4_000;
const MAX_META_LEN = 40;

const KIND_CONFIG = {
  bug: { label: "bug", prefix: "[Bug]" },
  feature: { label: "enhancement", prefix: "[Feature]" },
  feedback: { label: "feedback", prefix: "[Feedback]" },
};

function jsonResponse(body, status = 200) {
  return new Response(JSON.stringify(body), {
    status,
    headers: {
      "content-type": "application/json; charset=utf-8",
      "cache-control": "no-store",
    },
  });
}

function sanitizeSingleLine(value, maxLen) {
  if (typeof value !== "string") return "";
  return value.replace(/[\r\n]+/g, " ").trim().slice(0, maxLen);
}

function fencedBlock(content) {
  // Use a backtick fence strictly longer than any run in content so user text
  // cannot break out of the Markdown code block.
  const matches = content.match(/`+/g);
  const maxRun = matches ? Math.max(...matches.map((m) => m.length)) : 2;
  const fence = "`".repeat(Math.max(3, maxRun + 1));
  return `${fence}text\n${content}\n${fence}`;
}

function validatePayload(data) {
  if (!data || typeof data !== "object" || Array.isArray(data)) {
    return { error: "Request body must be a JSON object." };
  }

  // Optional honeypot field if ever added to forms.
  if (typeof data.website === "string" && data.website.trim() !== "") {
    return { error: "Submission rejected." };
  }

  const kindKey = typeof data.kind === "string" ? data.kind.trim().toLowerCase() : "";
  const kindCfg = KIND_CONFIG[kindKey];
  if (!kindCfg) {
    return { error: "Invalid submission type. Expected bug, feature, or feedback." };
  }

  const rawTitle = typeof data.title === "string" ? data.title : "";
  const title = rawTitle.replace(/[\r\n]+/g, " ").trim();
  if (title.length < MIN_TITLE_LEN || title.length > MAX_TITLE_LEN) {
    return {
      error: `Title must be between ${MIN_TITLE_LEN} and ${MAX_TITLE_LEN} characters.`,
    };
  }

  const rawDesc = typeof data.description === "string" ? data.description : "";
  const description = rawDesc.trim();
  if (description.length < MIN_DESCRIPTION_LEN || description.length > MAX_DESCRIPTION_LEN) {
    return {
      error: `Description must be between ${MIN_DESCRIPTION_LEN} and ${MAX_DESCRIPTION_LEN} characters.`,
    };
  }

  let diagnostics = "";
  if (data.diagnostics !== undefined && data.diagnostics !== null) {
    if (typeof data.diagnostics !== "string") {
      return { error: "Diagnostics must be a string." };
    }
    diagnostics = data.diagnostics.trim();
    if (diagnostics.length > MAX_DIAGNOSTICS_LEN) {
      return { error: `Diagnostics must be at most ${MAX_DIAGNOSTICS_LEN} characters.` };
    }
  }

  const appVersion = sanitizeSingleLine(data.app_version, MAX_META_LEN) || "unknown";
  const os = sanitizeSingleLine(data.os, MAX_META_LEN) || "unknown";

  return {
    value: {
      kindKey,
      kindCfg,
      title,
      description,
      diagnostics,
      appVersion,
      os,
    },
  };
}

function buildIssueBody({ kindKey, description, diagnostics, appVersion, os }) {
  const sections = [
    description,
    "",
    "---",
    `**Type:** ${kindKey}  `,
    `**App version:** ${appVersion}  `,
    `**OS:** ${os}`,
  ];

  if (diagnostics) {
    sections.push(
      "",
      "<details>",
      "<summary>Diagnostics</summary>",
      "",
      fencedBlock(diagnostics),
      "",
      "</details>"
    );
  }

  sections.push("", "_Submitted via Albatross Refresh Control._");
  return sections.join("\n");
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);

    if (request.method === "GET" && (url.pathname === "/" || url.pathname === "/health")) {
      return jsonResponse({ ok: true, service: "albatross-feedback-relay" }, 200);
    }

    if (request.method !== "POST" || (url.pathname !== "/" && url.pathname !== "/issues")) {
      return jsonResponse({ error: "Method or path not allowed." }, 405);
    }

    if (env.RATE_LIMITER && typeof env.RATE_LIMITER.limit === "function") {
      const clientKey = request.headers.get("cf-connecting-ip") || "unknown";
      const { success } = await env.RATE_LIMITER.limit({ key: clientKey });
      if (!success) {
        return jsonResponse(
          { error: "Too many submissions from your network. Please wait a minute and try again." },
          429
        );
      }
    }

    const contentType = (request.headers.get("content-type") || "").toLowerCase();
    if (!contentType.startsWith("application/json")) {
      return jsonResponse({ error: "Content-Type must be application/json." }, 415);
    }

    const rawBody = await request.text();
    const byteLength = new TextEncoder().encode(rawBody).byteLength;
    if (byteLength > MAX_BODY_BYTES) {
      return jsonResponse({ error: "Submission payload is too large." }, 413);
    }

    let parsed;
    try {
      parsed = JSON.parse(rawBody);
    } catch {
      return jsonResponse({ error: "Request body is not valid JSON." }, 400);
    }

    const validated = validatePayload(parsed);
    if (validated.error) {
      return jsonResponse({ error: validated.error }, 400);
    }

    if (!env.GITHUB_TOKEN || !env.GITHUB_OWNER || !env.GITHUB_REPO) {
      console.error("Missing required worker configuration (GITHUB_TOKEN/OWNER/REPO)");
      return jsonResponse({ error: "Feedback relay is not configured on the server." }, 500);
    }

    const { kindCfg, title } = validated.value;
    const issueTitle = `${kindCfg.prefix} ${title}`;
    const issueBody = buildIssueBody(validated.value);
    const ghUrl = `https://api.github.com/repos/${env.GITHUB_OWNER}/${env.GITHUB_REPO}/issues`;

    let ghResp;
    try {
      ghResp = await fetch(ghUrl, {
        method: "POST",
        headers: {
          authorization: `Bearer ${env.GITHUB_TOKEN}`,
          accept: "application/vnd.github+json",
          "x-github-api-version": "2022-11-28",
          "user-agent": "albatross-feedback-relay/1.0",
          "content-type": "application/json",
        },
        body: JSON.stringify({
          title: issueTitle,
          body: issueBody,
          labels: [kindCfg.label],
        }),
      });
    } catch (err) {
      console.error("GitHub API network error:", err);
      return jsonResponse({ error: "Could not reach GitHub. Please try again later." }, 502);
    }

    if (!ghResp.ok) {
      const errText = await ghResp.text();
      console.error("GitHub API error:", ghResp.status, errText.slice(0, 500));
      return jsonResponse({ error: "Failed to create GitHub issue." }, 502);
    }

    const created = await ghResp.json();
    return jsonResponse(
      {
        url: created.html_url,
        number: created.number,
      },
      201
    );
  },
};
