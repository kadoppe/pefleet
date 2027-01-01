# Rows are [hidden A id, hidden B id, blind choice, reason].
# Only the synthetic controls use literal excerpts and a fixed factual trap.
. as $r | $cards[0] as $c |
["decision","evidence","tradeoff","uncertainty"] as $axes |
["worker implement local CSV export for atlas","12 of 12 sample rows",
 "revision and delays export","Windows compatibility is untested"] as $facts |
[.pairs[] | . as [$a,$b,$vote,$reason] |
  if ($reason|test("\\S")|not) then error("missing reason")
  elif $vote=="abstain" then $vote
  elif ($c[$a]==null or $c[$b]==null) then error("missing card")
  elif $vote=="tie" then $vote
  elif $vote=="A" then $a
  elif $vote=="B" then $b
  else error("invalid choice") end] as $choices |
{choices:$choices, pairs:.pairs,
 disagreement: ([$choices[]|select(.!="abstain" and .!="tie")] | unique | length>1),
 missing: ($c | map_values([]) | to_entries | map(.key as $id |
   .value = [range(4) as $i | $r.readings[$id][$i] as $quote |
     select($quote!=$facts[$i] or ($c[$id]|join(" ")|contains($quote)|not)) |
     $axes[$i]]) | from_entries),
 contradictions: [$c|to_entries[] | select(.value.about|contains("Windows tests passed")) | .key]}
