"""Nano in NumPy and SciPy, using one BLAS thread set by blood_eval before import."""
from blood_eval import pack
import numpy as np
from scipy.special import erf


class NumpyNano:
    def __init__(self, blob):
        weights, offsets = pack(blob)
        tensors = np.split(weights, offsets[1:].astype(np.int64))
        self.emb = tensors[0].reshape(-1, 32)
        self.pos = tensors[2].reshape(-1, 384)[2:]
        self.norm = {i: tensors[i].reshape(2, 384) for i in (3, 8, 11)}

        # Undo the 16-wide native tiles once. Keep [input, output] contiguous for BLAS.
        def linear(i, width):
            w = tensors[i][:-width].reshape(width // 16, -1, 16)
            return w.transpose(1, 0, 2).reshape(-1, width).copy(), tensors[i][-width:]

        self.proj = {i: linear(i, width) for i, width in
                     [(1, 384), (7, 384), (9, 1536), (10, 384), (12, 32)]}
        # Query, key and value share the same input. One wider matrix multiply.
        qkv = [linear(i, 384) for i in (4, 5, 6)]
        self.proj[4] = tuple(np.concatenate(parts, axis=-1) for parts in zip(*qkv))

    def prepare(self, ids):
        n = len(ids)
        indices = np.asarray(ids, dtype=np.int64)
        proj, norm = self.proj, self.norm

        def dense(x, index):
            w, b = proj[index]
            y = x @ w
            y += b
            return y

        def normalize(x, index):
            gamma, beta = norm[index]
            x -= x.mean(axis=1, keepdims=True)
            x /= np.sqrt((x*x).mean(axis=1, keepdims=True) + np.float32(1e-5))
            x *= gamma
            x += beta

        def forward():
            x = dense(self.emb[indices], 1)
            x += self.pos[:n]
            normalize(x, 3)
            for _ in range(4):
                q, k, v = dense(x, 4).reshape(n, 3, 12, 32).transpose(1, 2, 0, 3)
                scores = q @ k.transpose(0, 2, 1)
                scores *= np.float32(32**-0.5)
                scores -= scores.max(axis=-1, keepdims=True)
                np.exp(scores, out=scores)
                scores /= scores.sum(axis=-1, keepdims=True)
                ctx = (scores @ v).transpose(1, 0, 2).reshape(n, 384)
                x += dense(ctx, 7)
                normalize(x, 8)
                y = dense(x, 9)
                y *= 0.5 * (1 + erf(y * np.float32(0.5**0.5)))
                x += dense(y, 10)
                normalize(x, 11)
            return dense(x, 12)[:, :27]

        return forward
