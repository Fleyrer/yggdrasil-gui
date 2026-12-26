"""Security checks of the NetworkManager plugin (runs as root in real use). Run: python3 -I tests/test_plugin.py"""
import importlib.machinery
import importlib.util
import json
import os
import tempfile
import unittest
from types import SimpleNamespace
from unittest import mock

HERE = os.path.dirname(os.path.abspath(__file__))
loader = importlib.machinery.SourceFileLoader("plugin", os.path.join(HERE, "..", "nm", "nm-yggdrasil-service"))
spec = importlib.util.spec_from_loader("plugin", loader)
plugin = importlib.util.module_from_spec(spec)
loader.exec_module(plugin)

ME = os.getuid()


class PluginSecurity(unittest.TestCase):
    def setUp(self):
        self.home = tempfile.mkdtemp()
        self.conf_dir = os.path.join(self.home, plugin.CONF_DIR)
        os.makedirs(self.conf_dir)
        self.user = SimpleNamespace(pw_dir=self.home, pw_uid=ME)

    def write_conf(self, conf, name="run.conf"):
        with open(os.path.join(self.conf_dir, name), "w") as f:
            json.dump(conf, f)

    def test_connection_must_have_exactly_one_owner(self):
        me = plugin.pwd.getpwuid(ME).pw_name
        self.assertEqual(plugin.owner({"connection": {"permissions": [f"user:{me}:"]}}).pw_uid, ME)
        for perms in ([], [f"user:{me}:", "user:root:"]):
            with self.assertRaises(ValueError):
                plugin.owner({"connection": {"permissions": perms}})

    def test_read_owned_refuses_links_and_other_owners(self):
        f = os.path.join(self.home, "f")
        with open(f, "w") as out:
            out.write("x")
        link = os.path.join(self.home, "link")
        os.symlink(f, link)
        self.assertEqual(plugin.read_owned(f, ME), "x")
        with self.assertRaises(OSError):
            plugin.read_owned(link, ME)  # O_NOFOLLOW
        with self.assertRaises(PermissionError):
            plugin.read_owned(f, ME + 1)

    def test_config_cannot_choose_where_root_puts_the_socket(self):
        self.write_conf({"AdminListen": "unix:///etc/evil.sock"})
        self.assertEqual(plugin.load_config(self.user)[0]["AdminListen"], "unix://" + plugin.SOCK)
        for open_to_network in ("tcp://127.0.0.1:9001", "tcp://0.0.0.0:9001", "tcp://[::]:9001"):
            self.write_conf({"AdminListen": open_to_network})
            self.assertEqual(plugin.load_config(self.user)[0]["AdminListen"], "unix://" + plugin.SOCK)

    def test_key_file_must_be_the_users_own_and_not_a_link(self):
        target = os.path.join(self.home, "key.pem")
        open(target, "w").close()
        link = os.path.join(self.home, "key-link.pem")
        os.symlink(target, link)
        self.write_conf({"PrivateKeyPath": link})
        with self.assertRaises(OSError):
            plugin.load_config(self.user)
        with open(target, "w") as f:
            f.write("-----BEGIN PRIVATE KEY-----")
        self.write_conf({"PrivateKeyPath": target})
        conf, key = plugin.load_config(self.user)
        # yggdrasil gets the bytes checked here, never the path a program could swap afterwards
        self.assertEqual(key, "-----BEGIN PRIVATE KEY-----")
        self.assertEqual(conf["PrivateKeyPath"], os.path.join(plugin.RUN, "key.pem"))

    def test_falls_back_to_main_config_and_fails_without_any(self):
        self.write_conf({"Peers": []}, "yggdrasil.conf")
        self.assertEqual(plugin.load_config(self.user)[0]["Peers"], [])
        os.remove(os.path.join(self.conf_dir, "yggdrasil.conf"))
        with self.assertRaises(FileNotFoundError):
            plugin.load_config(self.user)


class Multicast(unittest.TestCase):
    def test_dropped_only_when_the_system_denies_the_port(self):
        for error, left in ((PermissionError(13, "denied"), []), (OSError(98, "in use"), ["x"]), (None, ["x"])):
            conf = {"MulticastInterfaces": ["x"]}
            with mock.patch.object(plugin.socket.socket, "bind", side_effect=error):
                plugin.drop_blocked_multicast(conf)
            self.assertEqual(conf["MulticastInterfaces"], left)


class Gateway(unittest.TestCase):
    def test_uses_ip_peers_and_never_dns(self):
        g = plugin.gateway({"Peers": ["tls://example.invalid:443", "tcp://1.2.3.4:80"]})
        self.assertEqual(g.get_type_string(), "u")
        self.assertEqual(g.unpack(), plugin.struct.unpack("=I", bytes([1, 2, 3, 4]))[0])
        self.assertEqual(plugin.gateway({"Peers": ["tls://[2001:db8::1]:443"]}).get_type_string(), "ay")
        self.assertEqual(plugin.gateway({"Peers": ["tls://only.names:1"]}).unpack(), plugin.gateway({}).unpack())


if __name__ == "__main__":
    unittest.main()
