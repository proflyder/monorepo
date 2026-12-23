use std::fmt::Write as _;

use super::model::{Alert, ExchangeRate, Level, Pair, RateType, Rates};

#[must_use]
pub fn format(rates: &Rates, alerts: &[Alert]) -> String {
    let mut out = String::new();
    out.push_str("💱 <b>Курсы валют на kurs.kz</b>\n");
    out.push('\n');
    append_rate(&mut out, Pair::UsdToKzt, rates.usd_to_kzt);
    out.push('\n');
    append_rate(&mut out, Pair::RubToKzt, rates.rub_to_kzt);

    if alerts.is_empty() {
        return out;
    }

    let warnings: Vec<&Alert> = alerts
        .iter()
        .filter(|alert| alert.level == Level::Warning)
        .collect();
    let criticals: Vec<&Alert> = alerts
        .iter()
        .filter(|alert| alert.level == Level::Critical)
        .collect();

    if !warnings.is_empty() {
        out.push('\n');
        out.push_str("━━━━━━━━\n");
        out.push_str("⚠️ <b>ПРЕДУПРЕЖДЕНИЯ</b>\n");
        out.push('\n');
        for alert in warnings {
            append_alert(&mut out, alert);
        }
    }
    if !criticals.is_empty() {
        out.push('\n');
        out.push_str("━━━━━━━━\n");
        out.push_str("🚨 <b>КРИТИЧЕСКИЕ ИЗМЕНЕНИЯ</b>\n");
        out.push('\n');
        for alert in criticals {
            append_alert(&mut out, alert);
        }
    }
    out
}

fn append_rate(out: &mut String, pair: Pair, rate: ExchangeRate) {
    let _ = writeln!(out, "{} <b>{}</b>", pair.emoji(), pair.display_name());
    for (emoji, rate_type, value) in [
        ("💵", RateType::Sell, rate.sell),
        ("💸", RateType::Buy, rate.buy),
    ] {
        let _ = writeln!(
            out,
            "{emoji} {}: <code>{}</code> ₸",
            rate_type.label(),
            fmt2(value)
        );
    }
}

fn append_alert(out: &mut String, alert: &Alert) {
    let (direction_emoji, verb) = match alert.direction {
        super::model::Direction::Up => ("📈", "вырос"),
        super::model::Direction::Down => ("📉", "упал"),
    };
    let _ = writeln!(
        out,
        "{direction_emoji} {} <b>{}</b> ({}) {verb} на <code>{}%</code> за {}",
        alert.pair.emoji(),
        alert.pair.display_name(),
        alert.rate_type.label().to_lowercase(),
        fmt2(alert.change_percent.abs()),
        alert.period.display
    );
    let _ = writeln!(
        out,
        "   <code>{}</code> ₸ → <code>{}</code> ₸",
        fmt2(alert.old_rate),
        fmt2(alert.new_rate)
    );
    out.push('\n');
}

#[must_use]
pub fn fmt2(value: f64) -> String {
    format!("{value:.2}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::model::{Direction, Period};

    fn rates() -> Rates {
        Rates {
            usd_to_kzt: ExchangeRate {
                buy: 485.5,
                sell: 487.2,
            },
            rub_to_kzt: ExchangeRate {
                buy: 4.85,
                sell: 4.92,
            },
        }
    }

    #[test]
    fn go_percent_two_rounding_matches_the_x5_cases() {
        assert_eq!(fmt2(1.005), "1.00");
        assert_eq!(fmt2(2.675), "2.67");
        assert_eq!(fmt2(480.005), "480.00");
        assert_eq!(fmt2(0.805), "0.81");
        assert_eq!(fmt2(1.015), "1.01");
    }

    #[test]
    fn one_label_mapping_is_used_and_warnings_precede_criticals() {
        let warning = Alert {
            level: Level::Warning,
            period: Period::get("HOUR").expect("HOUR"),
            pair: Pair::UsdToKzt,
            rate_type: RateType::Sell,
            direction: Direction::Up,
            change_percent: 0.8,
            old_rate: 480.0,
            new_rate: 483.84,
        };
        let critical = Alert {
            level: Level::Critical,
            period: Period::get("DAY").expect("DAY"),
            pair: Pair::UsdToKzt,
            rate_type: RateType::Sell,
            direction: Direction::Down,
            change_percent: -2.5,
            old_rate: 500.0,
            new_rate: 487.5,
        };
        let text = format(&rates(), &[critical, warning]);
        assert!(text.contains("💵 Покупка: <code>487.20</code>"));
        assert!(text.contains("💸 Продажа: <code>485.50</code>"));
        assert!(text.contains("(покупка) вырос на <code>0.80%</code> за час"));
        let warnings = text.find("ПРЕДУПРЕЖДЕНИЯ").expect("warnings");
        let criticals = text.find("КРИТИЧЕСКИЕ ИЗМЕНЕНИЯ").expect("criticals");
        assert!(warnings < criticals);
        assert!(text.ends_with('\n'));
    }
}
