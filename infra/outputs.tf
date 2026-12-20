# What a later tool needs to find the servers. Ids and addresses, no secret.

output "network_id" {
  description = "Id of the private network."
  value       = hcloud_network.main.id
}

output "pool_servers" {
  description = "Each pool server by name: its id, role, location and private address."
  value = {
    for key, server in hcloud_server.pool : server.name => {
      id         = server.id
      role       = local.pool_servers[key].role
      location   = server.location
      private_ip = one(server.network[*].ip)
    }
  }
}

output "pool_limits" {
  description = "Each pool's declared size and the limits within which it may grow or shrink."
  value = {
    for role, pool in local.pools : role => { size = pool.size, min = pool.min, max = pool.max }
  }
}

output "database" {
  description = "The database server's id and private address, and its volume's id."
  value = {
    id         = hcloud_server.database.id
    private_ip = one(hcloud_server.database.network[*].ip)
    volume_id  = hcloud_volume.database.id
  }
}
