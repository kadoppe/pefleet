# The lines of a draft, read as raw text, become a line for each private thing that they may have in them.
include "common";

def hits($kind; $pattern): match($pattern; "g") | "\($kind): \(.string)";
# Too short in Latin letters, only a number, or part of nearly every address
def says_nothing:
  (length < 3 and test("^[ -~]*$")) or length < 2 or test("^[0-9]+$")
  or (ascii_downcase | IN("pefleet", "main", "master", "localhost", "git", "ssh", "http", "https", "www", "com", "org", "net",
    "github", "gitlab", "bitbucket", "github.com", "gitlab.com", "bitbucket.org", "users", "home"));

($names | split("\n") | map(select(says_nothing | not)) | unique) as $names
| foreach inputs as $text (0; . + 1;
    . as $line
    | ( ($text | hits("secret"; secret)),
        ($text | hits("URL"; "[A-Za-z][A-Za-z0-9+]*://[^\\s)>]+")),
        ($text | hits("host"; "(?i:\\b[a-z0-9-]+(\\.[a-z0-9-]+)*\\.(com|net|org|io|dev|app|ai|co|jp|cloud|local|internal)\\b)(/[^\\s)>]+)?")),
        ($text | hits("path"; "(?<![A-Za-z0-9_./~-])(~|/[A-Za-z0-9._-]+)/[^\\s)`\"']+|\\b[A-Za-z]:\\\\[^\\s]+|\\$\\{?[A-Z_]+\\}?/[^\\s)`\"']+")),
        ($text | hits("e-mail"; "[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(\\.[A-Za-z0-9-]+)+")),
        ($text | hits("account"; "(?<![A-Za-z0-9._%+/-])@[A-Za-z0-9][A-Za-z0-9-]+")),
        ($text | hits("number"; "#[0-9]+|\\b(?i:PR|MR|pull request|merge request|issue)\\s*[#!]?[0-9]+|\\b[A-Z][A-Z0-9]+-[0-9]{2,}\\b")),
        ($text | hits("commit"; "\\b[0-9a-f]{7,40}\\b") | select(test("[0-9]"))),
        ($names[] as $name
          # This is only faster, and knows no capital letters but those of ASCII.
          | select(($name | test("[^ -~]")) or ($text | ascii_downcase | contains($name | ascii_downcase)))
          # As a word, or as a part of one that is put together. Only signs of ASCII can mean something in a pattern.
          | ($name | gsub("(?<sign>[!-/:-@\\[-^`{-~])"; "\\\(.sign)")) as $pattern
          | select($text | test("(?<![A-Za-z0-9])" + $pattern + "(?![A-Za-z0-9])"; "i"))
          | "name: \($name)")
      ) | "\($file):\($line): \(.)")
