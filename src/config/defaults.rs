//! The defaults that are longer than a line: the template and the variables
//! cleared for a handed-over task.

/// The wrapper put around a handed-over task. `{task}`, `{cwd}` and `{access}`
/// are filled in.
pub const DEFAULT_TEMPLATE: &str = "\
You are carrying out a task handed over by another coding-assistant session. \
Nobody will answer questions, so make reasonable assumptions and state them.

Working directory: {cwd}
Access: {access}

Task:
{task}

When you are done, reply with the result first, then the files you read or \
changed, then anything left open. Keep it short.";

/// The variables cleared for every handed-over task unless the configuration
/// says otherwise: what selects an account, or the backend an account is
/// looked up on, for any backend a client can be switched to. The clients'
/// own account variables are not listed here; the adapters name those.
///
/// An entry is a prefix where a vendor's tools read a whole family of
/// variables, and a name where a prefix would take more than accounts. A pot
/// that needs one of them names it in its `env` or `env_pass`.
pub const DEFAULT_ENV_CLEAR: [&str; 9] = [
    // Amazon Bedrock: profile, keys, session token, config file.
    "AWS_*",
    // Key, token and base URL, and the project and resource of Vertex and
    // Foundry.
    "ANTHROPIC_*",
    // The switches that send Claude Code to Bedrock, Vertex or Foundry.
    "CLAUDE_CODE_USE_*",
    // Google Vertex: the credentials file, the project, an API key.
    "GOOGLE_*",
    // The project under its older name, which Google's libraries still read.
    "GCLOUD_PROJECT",
    // The directory, account and project of the gcloud CLI, where Google's
    // libraries look for a sign-in when no credentials file is named.
    "CLOUDSDK_*",
    // Microsoft Foundry: tenant, client, secret, certificate, and the
    // directory of the az CLI.
    "AZURE_*",
    // The GitHub CLI, whose sign-in Copilot falls back to: its directory,
    // its host and its tokens.
    "GH_*",
    // The token for a GitHub Enterprise host. A name and not `GITHUB_*`:
    // that prefix would also take what GitHub Actions tells a job about
    // itself.
    "GITHUB_ENTERPRISE_TOKEN",
];

/// The tools a session outside its profile may use when `on_mismatch` is
/// `handover`. Both do nothing outside the conversation: `AskUserQuestion`
/// puts a question to the user, which is how the assistant can tell them to
/// switch, and `TodoWrite` keeps the assistant's own to-do list. Neither
/// reads or writes a file, starts a process or reaches a network. Other
/// clients name their tools otherwise, so a Kiro or Copilot session lists its
/// own.
pub const DEFAULT_HANDOVER_TOOLS: [&str; 2] = ["AskUserQuestion", "TodoWrite"];
