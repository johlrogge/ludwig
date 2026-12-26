---
status: done
---

# Answer with a button

Joakim, 2026-12-22: "most messages would benefit from a 'as recommended' or 'yes' button etc when a message arrives in the console".

Done when a question can carry its likely answers, `ludwig ask --option "Yes" --option "No" "…"`, and the page shows each as a button beside the text box; one click answers with that text. A question that names a recommendation gets "As recommended" by itself. Free text stays possible. Related: #12 (ask in several parts, and amend answers).

2026-12-22: buttons are done (`ludwig ask --option`, to the operator only). "As recommended" remains.

Done (sweep 2026-12-26): buttons are built; a session offers "As recommended" with --option itself.
