import os
import subprocess
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
CURRENCY_NFT = HERE / "currency-bot/nft"


class CurrencyBotFirewallInstall(unittest.TestCase):
    def test_every_installed_file_exists_and_the_unit_is_enabled(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            bin_dir = root / "bin"
            bin_dir.mkdir()
            log = root / "log"
            values = root / "values.env"
            values.write_text("")
            for name, body in {
                "id": "echo 0",
                "nft": f'[ "$1" != list ] || [ -f "{root}/loaded" ] || exit 1; '
                       f'[ "$1" != -f ] || touch "{root}/loaded"; echo "nft $*" >> "{log}"',
                "install": f'[ -f "$3" ] || exit 1; echo "install $4" >> "{log}"',
                "systemctl": f'echo "systemctl $*" >> "{log}"',
                "home-deploy": 'while [ "$1" != --out ]; do shift; done; cp "$3" "$2/"',
            }.items():
                tool = bin_dir / name
                tool.write_text("#!/bin/sh\n" + body + "\n")
                tool.chmod(0o755)
            result = subprocess.run(
                ["bash", str(CURRENCY_NFT / "apply.sh"), "--env", str(values)],
                env={"PATH": f"{bin_dir}:{os.environ['PATH']}",
                     "NFT_BIN": str(bin_dir / "nft"),
                     "HOME_DEPLOY": str(bin_dir / "home-deploy")},
                stdin=subprocess.DEVNULL, capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            calls = log.read_text()
            self.assertIn("install /etc/home-currency-bot-nodeport.nft", calls)
            self.assertIn(
                "install /etc/systemd/system/home-currency-bot-firewall.service", calls)
            self.assertIn("systemctl enable home-currency-bot-firewall.service", calls)


class VoiceProxyFirewall(unittest.TestCase):
    def test_the_port_is_closed_by_a_rule_without_an_address_family(self):
        rules = [line.strip() for line in
                 (HERE / "voice-firewall/voice.nft").read_text().splitlines()
                 if line.strip().endswith((" accept", " drop"))]
        self.assertEqual(rules[-1], "tcp dport 8643 drop")
        self.assertEqual(rules[:-1], [
            'iifname "lo" accept',
            "tcp dport 8643 ip saddr { 192.0.2.27, 192.0.2.28 } accept",
        ])


if __name__ == "__main__":
    unittest.main()
