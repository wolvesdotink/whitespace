"""Reads passive-client-mlkem1024-mldsa87.json without any code of ours or of
OpenMLS: a member that only reads, written from RFC 9420, draft-ietf-hpke-pq
and the numbers of the suite. ML-KEM and ML-DSA come from OpenSSL 3.5, AES-GCM
from the Python package cryptography. See README.md."""

import hashlib
import hmac
import json
import subprocess
import sys
import tempfile
from pathlib import Path

from cryptography.hazmat.primitives.ciphers.aead import AESGCM

NH, NK, NN = 48, 32, 12  # SHA-384 and AES-256-GCM
EMPTY = b""


def u(length, value):
    return value.to_bytes(length, "big")


def vec(data):
    """opaque data<V>, RFC 9420 section 2.1.2."""
    n = len(data)
    head = u(1, n) if n < 64 else u(2, n | 0x4000) if n < 1 << 14 else u(4, n | 0x80000000)
    return head + data


class Reader:
    def __init__(self, data):
        self.data, self.at = data, 0

    def take(self, n):
        assert self.at + n <= len(self.data), "too short"
        self.at += n
        return self.data[self.at - n : self.at]

    def u(self, n):
        return int.from_bytes(self.take(n), "big")

    def vec(self):
        first = self.u(1)
        more = {0: 0, 1: 1, 2: 3}[first >> 6]
        return self.take((first & 0x3F) << (8 * more) | self.u(more))

    def list(self, read):
        inner, items = Reader(self.vec()), []
        while inner.at < len(inner.data):
            items.append(read(inner))
        return items

    def raw(self, read):
        """What `read` returns, and the bytes it read."""
        start = self.at
        value = read(self)
        return value, self.data[start : self.at]

    def end(self):
        assert self.at == len(self.data), "bytes at the end"


# The primitives.


def sha(*data):
    return hashlib.sha384(b"".join(data)).digest()


def mac(key, data):
    return hmac.new(key, data, "sha384").digest()


extract = mac  # HKDF-Extract(salt, ikm)


def expand(key, info, length):
    out, block, n = EMPTY, EMPTY, 1
    while len(out) < length:
        block = mac(key, block + info + bytes([n]))
        out, n = out + block, n + 1
    return out[:length]


def expand_label(secret, label, context, length):
    return expand(secret, u(2, length) + vec(b"MLS 1.0 " + label) + vec(context), length)


def derive(secret, label):
    return expand_label(secret, label, EMPTY, NH)


def openssl(*args, **files):
    with tempfile.TemporaryDirectory() as folder:
        for name, data in files.items():
            Path(folder, name).write_bytes(data)
        run = subprocess.run(["openssl", *args], cwd=folder, capture_output=True, check=True)
        out = Path(folder, "out")
        return out.read_bytes() if out.exists() else run.stdout


def der(tag, *parts):
    body = b"".join(parts)
    n = len(body)
    return bytes([tag]) + (u(1, n) if n < 128 else b"\x82" + u(2, n)) + body


ML_KEM_1024 = der(0x30, bytes.fromhex("060960864801650304") + b"\x04\x03")
ML_DSA_87 = der(0x30, bytes.fromhex("060960864801650304") + b"\x03\x13")


def kem_private(seed):
    return der(0x30, b"\x02\x01\x00", ML_KEM_1024, der(4, der(0x80, seed)))


def kem_public(seed):
    return openssl("pkey", "-inform", "DER", "-in", "key", "-pubout", "-outform", "DER", key=kem_private(seed))[-1568:]


def derive_key_pair(ikm):
    """DeriveKeyPair of draft-ietf-hpke-pq: SHAKE256 over a labeled input."""
    data = ikm + b"HPKE-v1KEM\x00\x42" + u(2, 13) + b"DeriveKeyPair" + u(2, 64)
    return hashlib.shake_256(data).digest(64)


def hpke_open(seed, info, sealed):
    """OpenBase of RFC 9180 for 0x0042, 0x0002, 0x0002."""
    encapsulated, ciphertext = sealed
    openssl_args = ["pkeyutl", "-decap", "-keyform", "DER", "-inkey", "key", "-in", "enc", "-secret", "out"]
    shared = openssl(*openssl_args, key=kem_private(seed), enc=encapsulated)
    suite = b"HPKE-v1" + b"HPKE\x00\x42\x00\x02\x00\x02"
    psk_id = extract(EMPTY, suite + b"psk_id_hash")
    context = b"\x00" + psk_id + extract(EMPTY, suite + b"info_hash" + info)
    secret = extract(shared, suite + b"secret")
    key = expand(secret, u(2, NK) + suite + b"key" + context, NK)
    nonce = expand(secret, u(2, NN) + suite + b"base_nonce" + context, NN)
    return AESGCM(key).decrypt(nonce, ciphertext, EMPTY)


def decrypt_with_label(seed, label, context, sealed):
    return hpke_open(seed, vec(b"MLS 1.0 " + label) + vec(context), sealed)


def check_signature(key, label, content, signature):
    public = der(0x30, ML_DSA_87, der(3, b"\x00", key))
    signed = vec(b"MLS 1.0 " + label) + vec(content)
    args = "pkeyutl -verify -pubin -keyform DER -inkey key -rawin -in msg -sigfile sig"
    openssl(*args.split(), key=public, msg=signed, sig=signature)


# The structures.


def read_leaf(r):
    start = r.at
    leaf = {"kind": 1, "key": r.vec(), "signer": r.vec()}
    assert r.u(2) == 1, "a basic credential"
    leaf["account"] = r.vec()
    for _ in range(5):  # the capabilities
        r.vec()
    leaf["source"] = r.u(1)
    if leaf["source"] == 1:
        r.take(16)  # the lifetime
    else:
        assert leaf["source"] == 3
        leaf["parent_hash"] = r.vec()
    r.vec()  # the extensions
    leaf["signed"] = r.data[start : r.at]
    leaf["signature"] = r.vec()
    leaf["raw"] = r.data[start : r.at]
    return leaf


def check_leaf(leaf, group_id, index):
    place = EMPTY if leaf["source"] == 1 else vec(group_id) + u(4, index)
    check_signature(leaf["signer"], b"LeafNodeTBS", leaf["signed"] + place, leaf["signature"])


def parent(key, parent_hash, unmerged):
    return {"kind": 2, "key": key, "parent_hash": parent_hash, "unmerged": unmerged}


def read_node(r):
    if not r.u(1):
        return None
    if r.u(1) == 1:
        return read_leaf(r)
    return parent(r.vec(), r.vec(), r.list(lambda r: r.u(4)))


def read_key_package(r):
    start = r.at
    assert (r.u(2), r.u(2)) == (1, 0x22)
    package = {"init_key": r.vec(), "leaf": read_leaf(r)}
    r.vec()
    signed = r.data[start : r.at]
    check_signature(package["leaf"]["signer"], b"KeyPackageTBS", signed, r.vec())
    check_leaf(package["leaf"], None, None)
    package["raw"] = r.data[start : r.at]
    return package


def read_sealed(r):
    return r.vec(), r.vec()


def read_proposal(r):
    assert r.u(1) == 1, "a proposal by value"
    kind = r.u(2)
    return kind, {1: read_key_package, 3: lambda r: r.u(4)}[kind](r)


def read_path(r):
    leaf = read_leaf(r)
    return leaf, r.list(lambda r: (r.vec(), r.list(read_sealed)))


class Tree:
    """The ratchet tree as a list of nodes, RFC 9420 section 4 and 7."""

    def __init__(self, nodes):
        while bin(len(nodes) + 1).count("1") != 1:
            nodes.append(None)
        self.nodes = nodes

    def children(self, x):
        half = (x & ~(x + 1) & (x ^ (x + 1))) + 1 >> 1  # 1 on level 1, 2 on level 2
        return x - half, x + half

    def way(self, leaf):
        """From the root to the node of `leaf`, each with its other child."""
        x, way = len(self.nodes) // 2, []
        while x != 2 * leaf:
            left, right = self.children(x)
            down, other = (left, right) if 2 * leaf < x else (right, left)
            way.append((x, down, other))
            x = down
        return way

    def resolution(self, x):
        node = self.nodes[x]
        if node:
            return [x] + [2 * leaf for leaf in node.get("unmerged", [])]
        if x % 2 == 0:
            return []
        left, right = self.children(x)
        return self.resolution(left) + self.resolution(right)

    def filtered_way(self, leaf):
        return [step for step in self.way(leaf) if self.resolution(step[2])]

    def hash(self, x=None):
        x = len(self.nodes) // 2 if x is None else x
        node = self.nodes[x]
        if x % 2 == 0:
            return sha(b"\x01", u(4, x // 2), b"\x01" + node["raw"] if node else b"\x00")
        own = b"\x00"
        if node:
            unmerged = b"".join(u(4, leaf) for leaf in node["unmerged"])
            own = b"\x01" + vec(node["key"]) + vec(node["parent_hash"]) + vec(unmerged)
        left, right = self.children(x)
        return sha(b"\x02", own, vec(self.hash(left)), vec(self.hash(right)))

    def remove(self, leaf):
        for x, _, _ in self.way(leaf):
            self.nodes[x] = None
        self.nodes[2 * leaf] = None
        while len(self.nodes) > 1 and not any(self.nodes[len(self.nodes) // 2 + 1 :: 2]):
            self.nodes = self.nodes[: len(self.nodes) // 2]

    def add(self, leaf):
        free = [x for x in range(0, len(self.nodes), 2) if not self.nodes[x]]
        if not free:
            free = [len(self.nodes) + 1]
            self.nodes += [None] * (len(self.nodes) + 1)
        self.nodes[free[0]] = leaf
        for x, _, _ in self.way(free[0] // 2):
            if self.nodes[x]:
                self.nodes[x]["unmerged"] = sorted(self.nodes[x]["unmerged"] + [free[0] // 2])
        return free[0]

    def merge(self, sender, leaf, keys):
        """Puts the path of a commit into the tree, section 7.5 and 7.9."""
        way = self.filtered_way(sender)
        assert len(way) == len(keys)
        for x, _, _ in self.way(sender):
            self.nodes[x] = None
        above = EMPTY
        for (x, _, other), key in zip(way, reversed(keys)):
            self.nodes[x] = parent(key, above, [])
            above = sha(vec(key), vec(above), vec(self.hash(other)))
        assert leaf["parent_hash"] == above, "the parent hash"
        self.nodes[2 * sender] = leaf


class Member:
    def __init__(self, file):
        package = read_key_package(Reader(file["key_package"]))
        init, own = file["init_private_key"], file["encryption_private_key"]
        assert kem_public(init) == package["init_key"]
        assert kem_public(own) == package["leaf"]["key"]
        reader = Reader(file["ratchet_tree"])
        self.tree = Tree(reader.list(read_node))
        reader.end()
        at = [n.get("raw") if n else None for n in self.tree.nodes].index(package["leaf"]["raw"])
        self.leaf, self.keys = at // 2, {at: own}

        r = Reader(file["welcome"])
        assert (r.u(2), r.u(2), r.u(2)) == (1, 3, 0x22)
        secrets = dict(r.list(lambda r: (r.vec(), read_sealed(r))))
        sealed_info = r.vec()
        r.end()
        reference = sha(vec(b"MLS 1.0 KeyPackage Reference"), vec(package["raw"]))
        r = Reader(decrypt_with_label(init, b"Welcome", sealed_info, secrets[reference]))
        joiner = r.vec()
        path_secret = r.vec() if r.u(1) else None
        assert r.vec() == EMPTY, "no pre-shared keys"
        welcome = derive(extract(joiner, bytes(NH)), b"welcome")
        key, nonce = (expand_label(welcome, l, EMPTY, n) for l, n in ((b"key", NK), (b"nonce", NN)))
        info = AESGCM(key).decrypt(nonce, sealed_info, EMPTY)
        r = Reader(info)
        assert (r.u(2), r.u(2)) == (1, 0x22)
        self.group_id, self.epoch, tree_hash = r.vec(), r.u(8), r.vec()
        self.confirmed, self.extensions = r.vec(), r.vec()
        assert tree_hash == self.tree.hash(), "the tree hash"
        r.vec()
        tag, signer = r.vec(), r.u(4)
        signed = info[: r.at]
        check_signature(self.tree.nodes[2 * signer]["signer"], b"GroupInfoTBS", signed, r.vec())
        for x in range(0, len(self.tree.nodes), 2):
            if self.tree.nodes[x]:
                check_leaf(self.tree.nodes[x], self.group_id, x // 2)
        if path_secret:
            self.climb(signer, path_secret)
        self.enter(joiner, tag)

    def context(self):
        parts = vec(self.tree.hash()) + vec(self.confirmed) + vec(self.extensions)
        return u(2, 1) + u(2, 0x22) + vec(self.group_id) + u(8, self.epoch) + parts

    def enter(self, joiner, tag):
        """The key schedule of section 8, and the confirmation of the epoch."""
        epoch = expand_label(extract(joiner, bytes(NH)), b"epoch", self.context(), NH)
        assert mac(derive(epoch, b"confirm"), self.confirmed) == tag, "the confirmation tag"
        self.interim = sha(self.confirmed, vec(tag))
        self.authenticator = derive(epoch, b"authentication")
        self.membership = derive(epoch, b"membership")
        self.sender_data = derive(epoch, b"sender data")
        self.encryption = derive(epoch, b"encryption")
        self.init = derive(epoch, b"init")

    def climb(self, sender, secret):
        """Takes the keys from the lowest node that both are under upwards."""
        shared = [x for x, down, _ in self.tree.filtered_way(sender) if x in self.above()]
        for x in reversed(shared):
            self.keys[x] = derive_key_pair(derive(secret, b"node"))
            assert kem_public(self.keys[x]) == self.tree.nodes[x]["key"], "a key of the path"
            secret = derive(secret, b"path")
        return secret

    def above(self):
        return [x for x, _, _ in self.tree.way(self.leaf)]

    def commit(self, message):
        r = Reader(message)
        assert (r.u(2), r.u(2)) == (1, 1), "a public message"
        assert (r.vec(), r.u(8), r.u(1)) == (self.group_id, self.epoch, 1)
        sender = r.u(4)
        r.vec()
        assert r.u(1) == 3, "a commit"
        proposals = r.list(read_proposal)
        assert r.u(1) == 1, "with a path"
        leaf, path = read_path(r)
        content = message[4 : r.at]
        signed = message[: r.at] + self.context()
        signature, tag = r.vec(), r.vec()
        signer = self.tree.nodes[2 * sender]["signer"]
        check_signature(signer, b"FramedContentTBS", signed, signature)
        member = mac(self.membership, signed + vec(signature) + vec(tag))
        assert r.vec() == member, "the membership tag"
        r.end()

        for kind, leaf_index in proposals:
            if kind == 3:
                self.tree.remove(leaf_index)
        added = [self.tree.add(p["leaf"]) for kind, p in proposals if kind == 1]
        way = self.tree.filtered_way(sender)
        self.tree.merge(sender, leaf, [key for key, _ in path])
        check_leaf(leaf, self.group_id, sender)
        self.epoch += 1
        self.keys = {x: k for x, k in self.keys.items() if x == 2 * self.leaf or x in self.above()}
        for x, _, _ in self.tree.way(sender):
            self.keys.pop(x, None)
        # The lowest node of the path that is above this member too.
        n = max(n for n, (x, _, _) in enumerate(way) if x in self.above())
        readers = [x for x in self.tree.resolution(way[n][2]) if x not in added]
        sealed = path[len(path) - 1 - n][1]
        assert len(readers) == len(sealed)
        own = next(i for i, x in enumerate(readers) if x in self.keys)
        context = self.context()  # with the transcript of the epoch before
        secret = decrypt_with_label(self.keys[readers[own]], b"UpdatePathNode", context, sealed[own])
        commit_secret = self.climb(sender, secret)
        self.confirmed = sha(self.interim, u(2, 1), content, vec(signature))
        joiner = expand_label(extract(self.init, commit_secret), b"joiner", self.context(), NH)
        self.enter(joiner, tag)

    def read(self, message):
        r = Reader(message)
        assert (r.u(2), r.u(2)) == (1, 2), "a private message"
        assert (r.vec(), r.u(8), r.u(1)) == (self.group_id, self.epoch, 1)
        head = message[4 : r.at]
        data, sealed_sender, ciphertext = r.vec(), r.vec(), r.vec()
        r.end()
        key, nonce = (
            expand_label(self.sender_data, l, ciphertext[:NH], n) for l, n in ((b"key", NK), (b"nonce", NN))
        )
        s = Reader(AESGCM(key).decrypt(nonce, sealed_sender, head))
        sender, generation, guard = s.u(4), s.u(4), s.take(4)
        secret = self.encryption
        for x, down, _ in self.tree.way(sender):
            secret = expand_label(secret, b"tree", b"left" if down < x else b"right", NH)
        ratchet = derive(secret, b"application")
        for n in range(generation):
            ratchet = expand_label(ratchet, b"secret", u(4, n), NH)
        key = expand_label(ratchet, b"key", u(4, generation), NK)
        nonce = expand_label(ratchet, b"nonce", u(4, generation), NN)
        nonce = bytes(a ^ b for a, b in zip(nonce, guard + bytes(NN - 4)))
        r = Reader(AESGCM(key).decrypt(nonce, ciphertext, head + vec(data)))
        plaintext, signature = r.vec(), r.vec()
        assert not any(r.data[r.at :]), "padding of zeros"
        content = vec(self.group_id) + u(8, self.epoch) + b"\x01" + u(4, sender) + vec(data)
        signed = u(2, 1) + u(2, 2) + content + b"\x01" + vec(plaintext) + self.context()
        check_signature(self.tree.nodes[2 * sender]["signer"], b"FramedContentTBS", signed, signature)
        return {"sender": sender, "authenticated_data": data.hex(), "plaintext": plaintext.hex()}


def main():
    here = Path(__file__).parent
    file = json.loads((here / "passive-client-mlkem1024-mldsa87.json").read_text())
    names = {device["account"]: device["name"] for device in file["devices"]}
    raw = {name: bytes.fromhex(v) for name, v in file.items() if name.endswith(("key", "package", "tree", "welcome"))}
    member = Member(raw)
    for n, epoch in enumerate(file["epochs"]):
        if n > 0:  # the welcome came with the first commit
            member.commit(bytes.fromhex(epoch["commit"]))
        assert (member.epoch, member.authenticator.hex()) == (epoch["epoch"], epoch["epoch_authenticator"])
        leaves = enumerate(member.tree.nodes[::2])
        assert epoch["members"] == [[i, names[leaf["account"].hex()]] for i, leaf in leaves if leaf]
        for message in epoch["messages"]:
            read = member.read(bytes.fromhex(message.pop("message")))
            assert read == message, (read, message)
        print(f"epoch {member.epoch}: {len(epoch['members'])} members, {len(epoch['messages'])} messages")


if __name__ == "__main__":
    sys.exit(main())
