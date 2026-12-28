# Each role is one object, so a person changes a role in one place. The
# defaults are a proposal: README.md says why each one, and what we rejected.

# Hetzner's locations in Germany (fsn1 Falkenstein, nbg1 Nuremberg) and
# Finland (hel1 Helsinki), the only ones the hosting rule of docs/PLAN.md
# allows. All three are in the network zone eu-central.
locals {
  allowed_locations = ["fsn1", "nbg1", "hel1"]
}

variable "name_prefix" {
  description = "Prefix of every resource name, so two declarations can share a project."
  type        = string
  default     = "whitespace"
}

variable "hub" {
  description = "The pool of hub servers that run ws-api."
  type = object({
    server_type = optional(string, "cpx22")
    image       = optional(string, "ubuntu-26.04")
    location    = optional(string, "fsn1")
    size        = optional(number, 1)
    min         = optional(number, 1)
    max         = optional(number, 3)
  })
  default = {}

  validation {
    condition     = contains(local.allowed_locations, var.hub.location)
    error_message = "hub.location must be fsn1, nbg1 or hel1: the hosting rule allows Germany and Finland only."
  }
  validation {
    condition     = var.hub.min >= 1 && var.hub.min <= var.hub.size && var.hub.size <= var.hub.max && floor(var.hub.size) == var.hub.size && floor(var.hub.min) == var.hub.min && floor(var.hub.max) == var.hub.max
    error_message = "hub.min, hub.size and hub.max must be whole numbers with 1 <= hub.min <= hub.size <= hub.max."
  }
}

variable "worker" {
  description = "The pool of worker servers that run ws-worker. Size 0 at the start: the hub server runs the worker too."
  type = object({
    server_type = optional(string, "cpx22")
    image       = optional(string, "ubuntu-26.04")
    location    = optional(string, "fsn1")
    size        = optional(number, 0)
    min         = optional(number, 0)
    max         = optional(number, 2)
  })
  default = {}

  validation {
    condition     = contains(local.allowed_locations, var.worker.location)
    error_message = "worker.location must be fsn1, nbg1 or hel1: the hosting rule allows Germany and Finland only."
  }
  validation {
    condition     = var.worker.min >= 0 && var.worker.min <= var.worker.size && var.worker.size <= var.worker.max && floor(var.worker.size) == var.worker.size && floor(var.worker.min) == var.worker.min && floor(var.worker.max) == var.worker.max
    error_message = "worker.min, worker.size and worker.max must be whole numbers with 0 <= worker.min <= worker.size <= worker.max."
  }
}

variable "reviewer" {
  description = "The pool of CPU servers for the comment reviewer's model server. Size 0 until the benchmark says a CPU is enough."
  type = object({
    server_type = optional(string, "ccx33")
    image       = optional(string, "ubuntu-26.04")
    location    = optional(string, "fsn1")
    size        = optional(number, 0)
    min         = optional(number, 0)
    max         = optional(number, 1)
  })
  default = {}

  validation {
    condition     = contains(local.allowed_locations, var.reviewer.location)
    error_message = "reviewer.location must be fsn1, nbg1 or hel1: the hosting rule allows Germany and Finland only."
  }
  validation {
    condition     = var.reviewer.min >= 0 && var.reviewer.min <= var.reviewer.size && var.reviewer.size <= var.reviewer.max && floor(var.reviewer.size) == var.reviewer.size && floor(var.reviewer.min) == var.reviewer.min && floor(var.reviewer.max) == var.reviewer.max
    error_message = "reviewer.min, reviewer.size and reviewer.max must be whole numbers with 0 <= reviewer.min <= reviewer.size <= reviewer.max."
  }
}

variable "transcoder" {
  description = "The pool of servers that make smaller versions of videos (ws-transcode). Size 0 until the owner rents one."
  type = object({
    server_type = optional(string, "cpx22")
    image       = optional(string, "ubuntu-26.04")
    location    = optional(string, "hel1")
    size        = optional(number, 0)
    min         = optional(number, 0)
    max         = optional(number, 5)
  })
  default = {}

  validation {
    condition     = contains(local.allowed_locations, var.transcoder.location)
    error_message = "transcoder.location must be fsn1, nbg1 or hel1: the hosting rule allows Germany and Finland only."
  }
  validation {
    condition     = var.transcoder.min >= 0 && var.transcoder.min <= var.transcoder.size && var.transcoder.size <= var.transcoder.max && floor(var.transcoder.size) == var.transcoder.size && floor(var.transcoder.min) == var.transcoder.min && floor(var.transcoder.max) == var.transcoder.max
    error_message = "transcoder.min, transcoder.size and transcoder.max must be whole numbers with 0 <= transcoder.min <= transcoder.size <= transcoder.max."
  }
}

variable "database" {
  description = "The one Postgres server and the volume that holds its data."
  type = object({
    server_type    = optional(string, "cpx32")
    image          = optional(string, "ubuntu-26.04")
    location       = optional(string, "fsn1")
    volume_size_gb = optional(number, 50)
  })
  default = {}

  validation {
    condition     = contains(local.allowed_locations, var.database.location)
    error_message = "database.location must be fsn1, nbg1 or hel1: the hosting rule allows Germany and Finland only."
  }
  # Hetzner's volumes FAQ: between 10 GB and 10 TB. A volume grows and
  # never shrinks, so start small.
  validation {
    condition     = var.database.volume_size_gb >= 10 && var.database.volume_size_gb <= 10240 && floor(var.database.volume_size_gb) == var.database.volume_size_gb
    error_message = "database.volume_size_gb must be a whole number from 10 to 10240."
  }
}

variable "storage_volume_size_gb" {
  description = "The volume for the files of hosted storage, attached to the first hub server. It grows and never shrinks."
  type        = number
  default     = 50

  validation {
    condition     = var.storage_volume_size_gb >= 10 && var.storage_volume_size_gb <= 10240 && floor(var.storage_volume_size_gb) == var.storage_volume_size_gb
    error_message = "storage_volume_size_gb must be a whole number from 10 to 10240."
  }
}

variable "backup" {
  description = "The Storage Box that takes the encrypted backups, and the public keys of `keys.sh new` that may write to it."
  type = object({
    type            = optional(string, "bx11")
    location        = optional(string, "hel1")
    ssh_public_keys = list(string)
  })

  validation {
    condition     = contains(local.allowed_locations, var.backup.location)
    error_message = "backup.location must be fsn1, nbg1 or hel1: the hosting rule allows Germany and Finland only."
  }
}

variable "backup_password" {
  description = "The Storage Box's password, which the API requires. The servers do not use it. It lands in the state."
  type        = string
  sensitive   = true
}

variable "ssh_public_keys" {
  description = "Public SSH keys put on every server at creation, and on none that runs already. Empty by default."
  type        = list(string)
  default     = []
}

variable "ssh_allowed_ips" {
  description = "Addresses or CIDR ranges that may reach port 22. Empty by default: SSH is closed."
  type        = list(string)
  default     = []

  validation {
    condition     = alltrue([for ip in var.ssh_allowed_ips : can(cidrhost(ip, 0))])
    error_message = "Each entry of ssh_allowed_ips must be a CIDR range, such as 192.0.2.10/32."
  }
}

variable "network_ip_range" {
  description = "The private network's range. The subnet takes its first /24."
  type        = string
  default     = "10.0.0.0/16"
}
