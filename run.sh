#!/bin/bash
# Rust Laptop Dashboard - Run Script

set -e

cd /home/whoami/laptop-dashboard-rust

echo "Building Rust dashboard..."
cargo build --release

echo "Starting on http://127.0.0.1:8080"
echo "Press Ctrl+C to stop"
echo ""

./target/release/laptop-dashboard