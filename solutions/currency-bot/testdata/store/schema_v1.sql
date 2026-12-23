-- currency-bot SQLite schema v1 with sample rows.
-- Frozen data. The store must open this file unchanged.

CREATE TABLE IF NOT EXISTS currency_history (
	id        INTEGER PRIMARY KEY AUTOINCREMENT,
	timestamp INTEGER NOT NULL,
	usd_buy   REAL NOT NULL,
	usd_sell  REAL NOT NULL,
	rub_buy   REAL NOT NULL,
	rub_sell  REAL NOT NULL
);
CREATE INDEX IF NOT EXISTS currency_history_timestamp ON currency_history(timestamp);

CREATE TABLE IF NOT EXISTS sent_alerts (
	id             INTEGER PRIMARY KEY AUTOINCREMENT,
	pair           TEXT NOT NULL,
	period         TEXT NOT NULL,
	rate_type      TEXT NOT NULL,
	level          TEXT NOT NULL,
	direction      TEXT NOT NULL,
	rate_at_alert  REAL NOT NULL,
	change_percent REAL NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS sent_alerts_key ON sent_alerts(pair, period, rate_type);

INSERT INTO currency_history (id, timestamp, usd_buy, usd_sell, rub_buy, rub_sell) VALUES (1, 1793448000000, 500.1, 501.2, 5.05, 5.15);
INSERT INTO currency_history (id, timestamp, usd_buy, usd_sell, rub_buy, rub_sell) VALUES (2, 1793444400000, 499.5, 500.25, 4.99, 5.09);
INSERT INTO currency_history (id, timestamp, usd_buy, usd_sell, rub_buy, rub_sell) VALUES (3, 1793361600000, 498, 499, 4.95, 5.05);

INSERT INTO sent_alerts (id, pair, period, rate_type, level, direction, rate_at_alert, change_percent) VALUES (1, 'USD_TO_KZT', 'HOUR', 'SELL', 'WARNING', 'UP', 501.2, 0.6);
INSERT INTO sent_alerts (id, pair, period, rate_type, level, direction, rate_at_alert, change_percent) VALUES (2, 'RUB_TO_KZT', 'DAY', 'BUY', 'CRITICAL', 'DOWN', 4.95, -2.1);
