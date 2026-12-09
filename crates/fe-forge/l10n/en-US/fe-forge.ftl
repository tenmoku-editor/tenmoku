# fe-forge's messages: why a forge request failed.

forge-unauthorized = the token wasn't accepted: it may have expired or been revoked
forge-rate-limited = too many requests: the rate limit was reached, try again later
forge-not-found = the repository or pull request wasn't found, or the token can't see it
forge-api = the server refused the request: { $message }
forge-malformed = the server's reply couldn't be read: { $detail }
forge-net = the server couldn't be reached: { $detail }

forge-status = it answered { $status }
forge-no-data = it has no data
forge-no-cursor = it says there are more pages but gives no new cursor
forge-too-many-pages =
    { $pages ->
        [one] it has more than { $pages } page
       *[other] it has more than { $pages } pages
    }
forge-bad-time = { $time } isn't a time
forge-unknown-value = { $field } is { $value }, which isn't known
forge-reply-too-large =
    { $max_bytes ->
        [one] the reply is over the limit of { $max_bytes } byte
       *[other] the reply is over the limit of { $max_bytes } bytes
    }
forge-header-name = { $name } isn't a header name
forge-header-value = the { $name } header's value can't be sent
