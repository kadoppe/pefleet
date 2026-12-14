# What sessions.sh and private.sh share. The format of the records belongs to Claude Code.

# What looks like a secret. This is a net, and not every secret looks like one.
def secret:
  "sk-[A-Za-z0-9_-]{16,}|[srp]k_(live|test)_[A-Za-z0-9]{10,}|gh[pousr]_[A-Za-z0-9]{20,}|github_pat_[A-Za-z0-9_]{20,}"
  + "|glpat-[A-Za-z0-9_-]{16,}|npm_[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|AIza[A-Za-z0-9_-]{30,}|xox[a-z]-[A-Za-z0-9-]{10,}"
  + "|eyJ[A-Za-z0-9_-]{10,}\\.[A-Za-z0-9_-]{10,}\\.[A-Za-z0-9_-]*|SG\\.[A-Za-z0-9_-]{16,}\\.[A-Za-z0-9_-]{16,}"
  + "|-----BEGIN [A-Z ]+-----[^-]*|(?i:bearer|basic)\\s+[A-Za-z0-9_.~+/-]{16,}=*|://[^\\s/:@]*:[^\\s/@]+@"
  + "|(?i:[a-z0-9_]*(password|passwd|secret|token|api_?key|access_?key)[a-z0-9_]*)[\"']?\\s*[=:]\\s*[^\\s]{6,}"
  + "|(?i:[a-z0-9_]*pass)=[^\\s]+";

# A request of pefleet to an agent. Those of older versions begin in another way, but have the rules too.
def is_request:
  contains("PEFLEET_DONE") and (contains("This is a request from pefleet.") or contains("--- Ground rules"));

def text:
  if type == "string" then .
  elif type == "array" then [.[] | objects | select(.type == "text") | .text | strings] | join("\n")
  else "" end;

# Older versions do not say where a message came from.
def by_person:
  (.isMeta or .isSidechain or .isCompactSummary | not) and ((.origin | objects | .kind) // "human") == "human";

# The text of a record that stands for something a person has typed, or "". What is typed while the agent works is in
# an attachment. Some of these texts still come from the system.
def typed:
  if .type == "user" and by_person then (.message | objects | .content | text) // ""
  elif .type == "attachment" and (.attachment | type) == "object" and .attachment.type == "queued_command"
    and (.attachment | by_person and (.commandMode // "prompt") == "prompt")
  then .attachment.prompt | text
  else "" end;
