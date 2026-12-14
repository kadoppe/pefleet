# One session, read as raw lines, becomes an object with what sessions.sh prints. Lines that are no JSON are skipped,
# because the last one may still be written.
include "common";

def within($tag): [match("<" + $tag + ">([\\s\\S]*?)</" + $tag + ">").captures[0].string][0] // "";
def seconds: try (sub("\\.[0-9]+Z$"; "Z") | fromdateiso8601) catch null;
# Only where a command can begin, so that a search for the word does not count
def calls_pefleet:
  test("(^|[;&|(\\n]|\\b(do|then|else|exec|env|time)\\s)\\s*([A-Za-z_][A-Za-z0-9_]*=[^\\s]*\\s+)*[\"']?([^\\s\"';&|()]*/)?pefleet[\"']?\\s+[a-z-]");
def of_system: test("^\\s*<(task-notification|local-command|bash-std|cross-session-message|agent-message|command-)|^\\s*Caveat:");

# Secrets go before the text is cut, because a half of one looks like nothing. The first cut only saves time.
def short($n):
  .[:20000] | gsub("<system-reminder[^>]*>[\\s\\S]*?(</system-reminder[^>]*>|\\z)"; "") | gsub(secret; "[secret]")
  | gsub("\\s*\\n\\s*"; " / ") | sub("^[\\s/]+(?=\\s)\\s*"; "") | sub("^\\s+"; "") | sub("[\\s/]+$"; "")
  | if length > $n then .[:$n] + "…" else . end;

# A text, or parts that each say what they are
def has_known_form:
  (.message | objects | .content)
  | type == "string" or (type == "array" and all(.[]; type == "object" and (.type | type) == "string" and (.type != "text" or (.text | type) == "string")));

# Only what is needed, because most of a session is something else
[inputs | fromjson? | objects
  | select(.type == "user" or .type == "assistant" or .type == "attachment" or (.message | type) == "object")] as $all
| [$all[] | select(.type == "user" or .type == "assistant")] as $messages
| ([$all[] | .version | strings] | last // "unknown") as $version

# What has to be so in every session. Otherwise nothing found would not mean that nothing was said. Only what is from
# the period or has no time counts, because a session can go on with another version of Claude Code.
| [$all[] | select([.timestamp | strings | seconds | numbers] | . == [] or .[0] >= $from)] as $recent
| (if any($recent[]; (.message | objects | .role | IN("user", "assistant")) and (.type | IN("user", "assistant") | not)
       and (.type | tostring | startswith("api-") | not)) then "a message of an unknown type"
   elif $messages == [] and $size > 65536 then "no message at all"
   elif any($messages[]; [.timestamp | strings | seconds | numbers] == []) then "no time of a known form"
   elif any($recent[] | select(.type == "user"); has_known_form | not) then "a message of an unknown form"
   elif ([$messages[] | select(.type == "assistant")] | length) >= 3 and all($messages[]; (.message.content | text) == "")
     and all($all[]; typed == "") then "no text of a person"
   else null end) as $problem

# Who has sent what is left out, so that another word for a person would be noticed
| [$recent[] | select(.type == "user" and (.isMeta or .isSidechain | not)) | .origin | objects | .kind | strings | select(. != "human")] as $others

| (reduce ($messages[] | select(.type == "assistant") | .message | objects | .content | arrays | .[] | objects
       | select(.type == "tool_use")) as $call
     ({}; .[$call.id | tostring] = (($call.input | objects | .command | strings) // ""))) as $calls

| [$all[]
    | (.timestamp | strings | seconds | numbers) as $at
    | select($at >= $from)
    | typed as $typed
    # A request to an agent that pefleet has taken over
    | if $typed | is_request then empty
      elif $typed | contains("<bash-input>") then
        $typed | within("bash-input") | {what: "ran by hand", said: short(600), pefleet: calls_pefleet}
      elif $typed | test("^\\s*<bash-std") then {what: "answer", said: ($typed | within("bash-stderr") | short(300))}
      elif $typed | contains("<command-args>") then
        ($typed | within("command-args") | short(600)) | select(. != "")
        | {what: "said", said: "\($typed | within("command-name")) \(.)"}
      elif $typed | test("^\\s*\\[Request interrupted") then {what: "interrupted", said: ""}
      elif $typed | of_system then empty
      elif $typed != "" then {what: "said", said: ($typed | short(600))} | select(.said != "")
      elif .type == "user" and (.isSidechain | not) then
        .message | objects | .content | arrays | .[] | objects
        | select(.type == "tool_result" and .is_error == true)
        | {what: "failed", command: ($calls[.tool_use_id | tostring] // ""), said: (.content | text | short(300))}
        | select(.command | calls_pefleet)
        # Refused before it ran
        | select(.said | test("^(The user doesn't want|Permission to use)") | not)
        | .command |= short(200)
      else empty end
    | .at = ($at | strflocaltime("%Y-%m-%d %H:%M"))]

# What a command of the person answered is in the next record.
| reduce .[] as $it ([];
    if $it.what != "answer" then . + [$it]
    elif length > 0 and .[-1].pefleet and $it.said != "" then .[-1].error = $it.said
    else . end)
| sort_by(.at)
| {
    version: $version, problem: $problem, others: $others,
    said: ([.[] | select(.what != "failed")] | length),
    failed: ([.[] | select(.what == "failed")] | length),
    lines: [.[] | "\(.at) \(.what)" + (if .command then ": \(.command) => \(.said)" elif .said != "" then ": \(.said)" else "" end)
      + (if .error then " => \(.error)" else "" end)]
  }
