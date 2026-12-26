#!/usr/bin/env python3
"""Generate a small self-contained Kimo arm rig; writes its descriptor to stdout."""

import json
import math
from typing import Any


def arm_scene() -> dict[str, Any]:
    vertices, indices, weights = [], [], []
    rings, sides = 17, 16
    for i in range(rings):
        x = 4 * i / (rings - 1)
        amount = min(1, max(0, x - 1.5))
        influence = [
            {"joint": joint, "weight": weight}
            for joint, weight in [("shoulder", 1 - amount), ("elbow", amount)]
            if weight > 0
        ]
        for j in range(sides + 1):
            angle = 2 * math.pi * (j % sides) / sides
            c, s = math.cos(angle), math.sin(angle)
            vertices.append(
                {
                    "position": [x, 0.32 * c, 0.32 * s],
                    "normal": [0, c, s],
                    "uv": [i / (rings - 1), j / sides],
                    "tangent": [1, 0, 0, 1],
                }
            )
            weights.append(influence)
    for i in range(rings - 1):
        for j in range(sides):
            a = i * (sides + 1) + j
            b, c = a + 1, a + sides + 1
            indices += [[a, b, c], [b, c + 1, c]]
    bind = {"translation": [2, 0, 0], "rotation": [1, 0, 0, 0], "scale": [1, 1, 1]}
    bent = dict(
        bind, rotation=[math.cos(math.radians(40)), 0, 0, math.sin(math.radians(40))]
    )
    return {
        "sources": [
            {
                "kind": "skin",
                "skin": {
                    "stream": {"vertices": vertices, "indices": indices},
                    "joints": [
                        {
                            "id": "shoulder",
                            "parent": None,
                            "bind_local": dict(bind, translation=[0, 0, 0]),
                        },
                        {
                            "id": "elbow",
                            "parent": "shoulder",
                            "bind_local": bind,
                            "keys": [
                                {"time": 0, "local": bind},
                                {"time": 2, "local": bent},
                            ],
                        },
                    ],
                    "weights": weights,
                    "method": "dual_quaternion",
                },
            },
        ],
        "nodes": [
            {
                "source": 0,
                "material": 0,
                "world": [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]],
            },
            {
                "source": 0,
                "material": 0,
                "world": [[1, 0, 0, 0], [0, 1, 0, -1.75], [0, 0, 1, 0.2], [0, 0, 0, 1]],
            },
        ],
        "materials": [
            {
                "albedo": [0.65, 0.2, 0.06],
                "metallic": 0.22,
                "roughness": 0.4,
                "ao_strength": 1,
                "normal_scale": 1,
                "double_sided": False,
            }
        ],
        "lights": [
            {
                "kind": "directional",
                "travel_direction": [0.3, 0.25, 1],
                "radiance": [4, 3, 2],
            }
        ],
        "camera": {
            "eye": [2, 0, -7],
            "pan": 0,
            "tilt": 0,
            "roll": 0,
            "sensor_height": 24,
            "focal_length": 35,
            "near": 0.1,
        },
    }


if __name__ == "__main__":
    print(json.dumps(arm_scene(), separators=(",", ":"), allow_nan=False))
