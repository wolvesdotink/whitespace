# One firewall per role, applied by label, so a server that joins a pool
# later gets its role's firewall without a change here.
#
# Hetzner's firewalls filter only the public interface. Its firewall FAQ:
# "Can Firewalls secure traffic to my private Hetzner Cloud Networks? Not
# yet." So the database takes connections from the private network because
# its firewall lets nothing in from the public side, and Postgres listens on
# its private address only. That last part is the host's setup, not this.
locals {
  # Every role gets a firewall: each pool and the database. A role added to
  # the pools is closed to the public until it is named here.
  firewall_roles = toset(concat(keys(local.pools), ["database"]))
  # The public ports a role opens. Only the hub's HTTPS port.
  public_tcp_ports = {
    hub = ["443"]
  }
  everyone = ["0.0.0.0/0", "::/0"]
}

resource "hcloud_firewall" "role" {
  for_each = local.firewall_roles
  name     = "${var.name_prefix}-${each.key}"

  dynamic "rule" {
    for_each = lookup(local.public_tcp_ports, each.key, [])
    content {
      description = "The public reaches the hub over HTTPS"
      direction   = "in"
      protocol    = "tcp"
      port        = rule.value
      source_ips  = local.everyone
    }
  }

  # SSH stays closed unless ssh_allowed_ips names who may use it.
  dynamic "rule" {
    for_each = length(var.ssh_allowed_ips) > 0 ? ["22"] : []
    content {
      description = "SSH from the addresses in ssh_allowed_ips"
      direction   = "in"
      protocol    = "tcp"
      port        = rule.value
      source_ips  = var.ssh_allowed_ips
    }
  }

  apply_to {
    label_selector = "service=${var.name_prefix},role=${each.key}"
  }
}
