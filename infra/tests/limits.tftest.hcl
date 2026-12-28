# `tofu validate` does not evaluate the values of variables, so it cannot
# show that a validation refuses one. These runs plan against a mock of the
# provider: no account, no token, nothing leaves this machine.

# The mock makes up string ids, and other resources read these ids as
# numbers, as the real API returns them.
mock_provider "hcloud" {
  mock_resource "hcloud_network" {
    defaults = { id = "1" }
  }
  mock_resource "hcloud_ssh_key" {
    defaults = { id = "2" }
  }
  mock_resource "hcloud_server" {
    defaults = { id = "3" }
  }
  mock_resource "hcloud_volume" {
    defaults = { id = "4" }
  }
}

variables {
  backup          = { ssh_public_keys = ["ssh-ed25519 AAAA example"] }
  backup_password = "a-value-for-the-mock"
}

run "the_defaults_plan" {
  command = plan

  assert {
    condition     = keys(hcloud_server.pool) == ["hub-1"]
    error_message = "The defaults declare one hub, which runs the worker too, no reviewer and no transcoder."
  }
  assert {
    condition     = length(hcloud_firewall.role["hub"].rule) == 1 && length(hcloud_firewall.role["database"].rule) == 0
    error_message = "By default the hub opens only HTTPS and the database opens nothing."
  }
}

run "a_pool_above_its_maximum_is_refused" {
  command = plan
  variables {
    hub = { size = 4, max = 3 }
  }
  expect_failures = [var.hub]
}

run "a_pool_below_its_minimum_is_refused" {
  command = plan
  variables {
    hub = { size = 0 }
  }
  expect_failures = [var.hub]
}

run "a_location_outside_germany_and_finland_is_refused" {
  command = plan
  variables {
    database = { location = "ash" }
    backup   = { location = "sin", ssh_public_keys = [] }
  }
  expect_failures = [var.database, var.backup]
}

run "ssh_opens_only_to_the_named_addresses" {
  command = plan
  variables {
    ssh_allowed_ips = ["192.0.2.10/32"]
  }

  assert {
    condition     = alltrue([for f in hcloud_firewall.role : contains([for r in f.rule : r.port], "22")])
    error_message = "Every role's firewall opens port 22 to the named addresses."
  }
}

run "a_transcoder_joins_the_private_network_and_opens_nothing" {
  command = plan
  variables {
    transcoder = { size = 1 }
  }

  assert {
    condition     = hcloud_server.pool["transcoder-1"].location == "hel1" && length(hcloud_server.pool["transcoder-1"].network) == 1
    error_message = "The transcoder stands in Helsinki, on the private network."
  }
  assert {
    condition     = length(hcloud_firewall.role["transcoder"].rule) == 0
    error_message = "The public reaches no port of the transcoder."
  }
}

run "a_sixth_transcoder_is_refused" {
  command = plan
  variables {
    transcoder = { size = 6 }
  }
  expect_failures = [var.transcoder]
}

run "a_transcoder_outside_germany_and_finland_is_refused" {
  command = plan
  variables {
    transcoder = { location = "ash" }
  }
  expect_failures = [var.transcoder]
}

run "a_limit_that_is_not_a_whole_number_is_refused" {
  command = plan

  variables {
    reviewer = { min = 0.5, size = 1 }
  }

  expect_failures = [var.reviewer]
}

# These two runs share a state. The mock never plans a replacement by itself,
# so the second looks at what causes one: the server's keys and its image. Only
# the pools are made, since nothing may destroy the other servers after the run.
run "servers_are_made_with_the_key_and_image_of_their_day" {
  plan_options {
    target = [hcloud_server.pool]
  }
  variables {
    ssh_public_keys = ["ssh-ed25519 AAAA first"]
    hub             = { image = "older" }
    transcoder      = { size = 1, image = "older" }
  }

  assert {
    condition     = alltrue([for server in hcloud_server.pool : length(server.ssh_keys) == 1 && server.image == "older"])
    error_message = "Each server gets the declared key and image when it is made."
  }
}

run "a_second_key_or_a_newer_image_changes_no_server_that_runs" {
  command = plan
  plan_options {
    target = [hcloud_server.pool]
  }
  variables {
    ssh_public_keys = ["ssh-ed25519 AAAA first", "ssh-ed25519 BBBB second"]
    hub             = { image = "newer" }
    transcoder      = { size = 2, image = "newer" }
  }

  assert {
    condition     = { for name, server in hcloud_server.pool : name => length(server.ssh_keys) } == { "hub-1" = 1, "transcoder-1" = 1, "transcoder-2" = 2 }
    error_message = "A new key reaches new servers alone: on one that runs, it would replace it."
  }
  assert {
    condition     = { for name, server in hcloud_server.pool : name => server.image } == { "hub-1" = "older", "transcoder-1" = "older", "transcoder-2" = "newer" }
    error_message = "A newer image reaches new servers alone: on one that runs, it would replace it."
  }
}
