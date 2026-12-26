---
status: doing
roadmap: reliable
---

# Send again after a timeout without recording twice

Found in the review of #9 (let sessions talk to each other). The CLI gives the daemon 5 seconds to reply. When it gives up, the daemon may or may not have recorded the message, and the error says so. A session that sends it again can then record it twice: the operator or a repo gets the same question under two numbers, and an answer to one leaves the other open.

## Done when

- Sending a message again after a lost connection or a timeout never records it twice, also when the daemon was restarted in between.
- The one who sends it again gets the number of the message that was already recorded.

## Proposed fix, from the review

- The sender makes a key for each message, and keeps it for the retry.
- The key is stored in the message's fact, so that it survives a restart. Facts from before have none.
- The daemon that gets a key it already knows records nothing, and returns the existing number.

## To settle

- Who sends again: the CLI by itself, or the session with a key that the error message gives it.
