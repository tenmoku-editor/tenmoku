# Access policy for the payments API.
package payments.authz

import rego.v1
import data.roles

default allow := false

default max_amount := 100

# v1 style: the body follows `if`.
allow if {
	input.user.name == "admin"
}

allow if {
	not denied
	some role in input.user.roles
	role in roles.payers
	input.amount <= max_amount
}

# v0 style head with a body in braces.
denied {
	input.user.suspended == true
}

max_amount := 10000 if {
	input.user.tier == "gold"
}

all_approved if {
	every item in input.items {
		item.approved
	}
}

big_items := [x | some x in input.items; x.price > 1500.5]

names := {n | n := input.users[_].name}

lookup := {k: v | some k, v in input.tags}

is_valid(x) := y if {
	y := count(x) > 0
}

greeting := $"hello {input.user.name}"

path := `^/api/v[0-9]+/pay$`

nothing := null

test_admin_allowed if {
	allow with input as {"user": {"name": "admin", "roles": ["dev"]}, "amount": 5}
}

deny contains msg if {
	input.amount > 1000
	msg := sprintf("amount %d is too high", [input.amount])
}

allow_or_default := x if {
	x := input.fallback
} else := false
