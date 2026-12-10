function oldTotal(lines) {
  return lines.reduce((sum, line) => sum + line.price, 0);
}

module.exports = { oldTotal };
