# The machines of the 10 TB comparison on AWS (docs/benchmarks.md, "A cluster"): data nodes with local NVMe disks and
# one machine that sends the load, in one placement group. They cost money for as long as they exist:
# `terraform destroy` ends that.

terraform {
  required_version = ">= 1.6"
  required_providers {
    aws = {
      source  = "hashicorp/aws"
      version = "~> 6.0"
    }
  }
}

variable "region" {
  type    = string
  default = "eu-north-1"
}

variable "nodes" {
  description = "How many data nodes, three or more."
  type        = number
  default     = 3
  validation {
    condition     = var.nodes >= 3
    error_message = "A cluster that survives a lost node has three nodes or more."
  }
}

variable "node_type" {
  description = "An arm64 instance type with a local NVMe disk."
  type        = string
  default     = "i8g.2xlarge"
}

variable "loader_type" {
  description = "An arm64 instance type for the load generator."
  type        = string
  default     = "c8g.4xlarge"
}

variable "key_name" {
  description = "The name of an EC2 key pair that exists in the region."
  type        = string
}

variable "operator_cidr" {
  description = "The only addresses that reach SSH, such as 203.0.113.7/32."
  type        = string
  validation {
    condition     = can(cidrhost(var.operator_cidr, 0)) && !endswith(var.operator_cidr, "/0")
    error_message = "Give your own address, not the whole internet: the servers run without security."
  }
}

provider "aws" {
  region = var.region
  default_tags {
    tags = { project = "edgewit-bench" }
  }
}

data "aws_ssm_parameter" "image" {
  name = "/aws/service/ami-amazon-linux-latest/al2023-ami-kernel-default-arm64"
}

resource "aws_vpc" "bench" {
  cidr_block = "10.42.0.0/16"
}

resource "aws_internet_gateway" "bench" {
  vpc_id = aws_vpc.bench.id
}

resource "aws_subnet" "bench" {
  vpc_id                  = aws_vpc.bench.id
  cidr_block              = "10.42.1.0/24"
  map_public_ip_on_launch = true
}

resource "aws_route_table" "bench" {
  vpc_id = aws_vpc.bench.id
  route {
    cidr_block = "0.0.0.0/0"
    gateway_id = aws_internet_gateway.bench.id
  }
}

resource "aws_route_table_association" "bench" {
  subnet_id      = aws_subnet.bench.id
  route_table_id = aws_route_table.bench.id
}

resource "aws_security_group" "bench" {
  name        = "edgewit-bench"
  description = "SSH from the operator; everything between the machines"
  vpc_id      = aws_vpc.bench.id
  ingress {
    description = "SSH"
    from_port   = 22
    to_port     = 22
    protocol    = "tcp"
    cidr_blocks = [var.operator_cidr]
  }
  ingress {
    description = "Between the machines"
    from_port   = 0
    to_port     = 0
    protocol    = "-1"
    self        = true
  }
  egress {
    from_port   = 0
    to_port     = 0
    protocol    = "-1"
    cidr_blocks = ["0.0.0.0/0"]
  }
}

resource "aws_placement_group" "bench" {
  name     = "edgewit-bench"
  strategy = "cluster"
}

locals {
  machines = merge(
    { for n in range(var.nodes) : "node-${n + 1}" => var.node_type },
    { loader = var.loader_type },
  )
}

resource "aws_instance" "bench" {
  for_each                    = local.machines
  ami                         = data.aws_ssm_parameter.image.value
  instance_type               = each.value
  key_name                    = var.key_name
  subnet_id                   = aws_subnet.bench.id
  vpc_security_group_ids      = [aws_security_group.bench.id]
  placement_group             = aws_placement_group.bench.name
  user_data                   = file("${path.module}/prepare.sh")
  user_data_replace_on_change = true
  metadata_options {
    http_tokens = "required"
  }
  root_block_device {
    volume_type = "gp3"
    volume_size = 100
    encrypted   = true
  }
  # A newer image must not replace machines that hold a loaded index.
  lifecycle {
    ignore_changes = [ami]
  }
  tags = { Name = "edgewit-bench-${each.key}" }
}

output "loader" {
  description = "Where to run edgewit-bench."
  value       = aws_instance.bench["loader"].public_ip
}

output "hosts" {
  description = "HOSTS for start.sh: the public addresses of the data nodes."
  value       = join(",", [for n in range(var.nodes) : aws_instance.bench["node-${n + 1}"].public_ip])
}

output "nodes" {
  description = "NODES for start.sh, and the servers for edgewit-bench: the private addresses of the data nodes."
  value       = join(",", [for n in range(var.nodes) : aws_instance.bench["node-${n + 1}"].private_ip])
}
