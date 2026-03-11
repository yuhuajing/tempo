#!/bin/bash
set -e

# 1. 杀死所有 tempo 进程
echo "Killing all tempo processes..."
pkill tempo || true

# 2. 清理 my-localnet 目录
if [ -d "./my-localnet" ]; then
    echo "Removing ./my-localnet directory..."
    rm -rf ./my-localnet
else
    echo "./my-localnet directory does not exist, skipping..."
fi

# 3. 清理日志文件
if ls orqus-sx*.log 1> /dev/null 2>&1; then
    echo "Removing orqus-sx*.log files..."
    rm orqus-sx*.log
else
    echo "No orqus-sx*.log files found."
fi

# 4. 清理 cargo 构建缓存 (可选，取消注释以启用)
# echo "Cleaning cargo build artifacts..."
# cargo clean

echo "Cleanup complete! You can now regenerate the localnet."
