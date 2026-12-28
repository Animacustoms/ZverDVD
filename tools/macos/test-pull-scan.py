#!/usr/bin/env python3
"""Compare pull_prep records and counters. No title, Wine or third-party packages.

Default: run the embedded kernel bodies as C++20 on 64 host threads, with scalar
SIMD collectives, checking every prefix independently. --metal: build the real
pipelines and compare them on a Mac. Neither path is a frame-time benchmark.
"""
import argparse
import ast
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile


BRIDGE = Path(__file__).with_name("metal-bridge.sh")
COMMON = r"""
#include <algorithm>
#include <array>
#include <cassert>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <vector>
using uint = unsigned int;
using ulong = unsigned long;
using uchar = unsigned char;
using Words = std::vector<uint>;
static_assert(sizeof(ulong) == 8);
struct Input {
    std::vector<PullJob> jobs;
    Words args, ring, out, header;
    PullParams p;
    Input(uint n, uint kind, uint ahead) :
        jobs(n), args(n * 3), ring(16384 + 16), out((n + 2) * 16, 0xababababu), header(18) {
        uint bytes = 65536;
        if (kind == 1) bytes = 1u << 28;  // no cull cells read for this large logical ring
        if (kind == 5) bytes = 64 * 32;   // exactly 64 draws fit
        p = {n, bytes, ahead, kind == 1 ? 1u : 3u};
        header[0] = kind == 5 ? 0u : (kind & 1 ? bytes - 64 : bytes / 2);
        header[1] = 123;
        header[8] = bytes / 4;
        header[9] = 3 * bytes / 4;
        if (p.n00 & 2) {
            for (uint k = 0; k < 6; ++k) ring[bytes / 4 + k] = 100 + k;
        }
        uint seed = n * 37 + kind;
        auto next = [&] { return seed = 1664525u * seed + 1013904223u; };
        for (uint i = 0; i < n; ++i) {
            uint g = 1 + next() % 7, threads = 1 + next() % 16, stride = 4 * (1 + next() % 16);
            bool indirect = (i % 3 != 1);
            if (kind == 1) { g = 2; threads = 32; stride = 60; indirect = false; }
            if (kind == 2) { g = 65535; threads = 255; stride = 4096; }
            if (kind == 3) { g = 0; indirect = true; }
            if (kind == 4) { g = next() % 65536; threads = 128; stride = 4096; }
            if (kind == 5) { g = 1; threads = 1; stride = 8; indirect = false; }
            args[3*i] = kind == 2 ? 0xffffffffu : g;
            args[3*i+1] = kind == 0 && i % 5 == 0 ? 0 : 1;
            args[3*i+2] = kind == 0 && i % 7 == 0 ? 0 : 1;
            // A nonzero address is a placeholder for an indirect draw.
            jobs[i] = {indirect ? 1ul : 0ul, g, threads | ((i % 7) << 8), stride, 64 * (i+1)};
        }
    }
    void bind(ulong address) {
        for (uint i = 0; i < p.jobs; ++i)
            if (jobs[i].args_gpu) jobs[i].args_gpu = address + 12ul * i;
    }
};
static_assert(sizeof(PullJob) == 24 && sizeof(PullParams) == 16);
static void same(const Words &a, const Words &b, const char *what, uint id) {
    for (size_t i = 0; i < a.size(); ++i) {
        if (a[i] == b[i]) continue;
        std::fprintf(stderr, "case %u %s word %zu, reference %u scan %u\n", id, what, i, a[i], b[i]);
        std::exit(1);
    }
}
int run(std::vector<Input>&);
static int suite() {
    std::vector<Input> inputs;
    for (uint n : {1, 2, 31, 32, 33, 63, 64, 65, 95, 96, 97, 127, 128, 129, 257, 513})
        for (uint k = 0; k < 6; ++k)
            for (uint ahead : {0, 1}) inputs.emplace_back(n, k, ahead);
    return run(inputs);
}
"""

CPU = r"""
#include <atomic>
#include <barrier>
#include <thread>
using namespace std;
static std::barrier<> all_lanes(64), lower(32), upper(32);
static thread_local uint tid;
static thread_local uint syncs;
static uint lanes[64];
static uint simd_prefix_inclusive_sum(uint v) {
    auto &group = tid < 32 ? lower : upper;
    lanes[tid] = v;
    group.arrive_and_wait();
    uint sum = 0;
    for (uint k = tid & ~31u; k <= tid; ++k) sum += lanes[k];
    group.arrive_and_wait();
    return sum;
}
#define device
#define constant const
#define kernel
#define threadgroup static
#define threadgroup_barrier(x) do { ++syncs; all_lanes.arrive_and_wait(); } while (false)
static vector<ulong> expect_end;
@KERNELS@
#undef device
#undef constant
#undef kernel
#undef threadgroup
#undef threadgroup_barrier
static_assert(sizeof(PullHead) == 18 * sizeof(uint));
static Words dump(const PullHead &h) {
    return {h.cursor, h.units, h.wraps, h.overflows, h.draws, h.groups, h.empty, h.pass_most,
            h.prev_start, h.prev_end, h.n00, h.n00_x, h.cull_seen, h.cull_outside, h.cull_back,
            h.cull_gone, h.cull_with, h.cull_without};
}
int run(vector<Input> &cases) {
    vector<thread> pool;
    PullHead a{}, b{};
    Words out_a, out_b;
    for (uint lane = 0; lane < 64; ++lane) pool.emplace_back([&,lane] {
        tid = lane;
        uint id = 0;
        for (auto &x : cases) {
            if (lane == 0) {
                x.bind(reinterpret_cast<ulong>(x.args.data()));
                out_a = out_b = x.out;
                for (auto *h : {&a, &b}) {
                    h->cursor = x.header[0]; h->units = x.header[1];
                    h->prev_start = x.header[8]; h->prev_end = x.header[9];
                    h->wraps = h->overflows = h->draws = h->groups = h->empty = h->pass_most = 0;
                    h->n00 = h->n00_x = h->cull_seen = h->cull_outside = h->cull_back = 0;
                    h->cull_gone = h->cull_with = h->cull_without = 0;
                }
                ulong bytes = 0;
                expect_end.clear();
                for (auto j : x.jobs) {
                    bytes += stock::need_of(j, stock::groups_of(j));
                    expect_end.push_back(bytes);
                }
            }
            all_lanes.arrive_and_wait();
            const uint tiles = (x.p.jobs + 63) / 64;
            syncs = 0;
            stock::pull_prep(x.jobs.data(), (uchar*)out_a.data(), a, x.p, x.ring.data(), lane);
            assert(syncs == 2 + 15 * tiles);
            all_lanes.arrive_and_wait();
            syncs = 0;
            scan::pull_prep(x.jobs.data(), (uchar*)out_b.data(), b, x.p, x.ring.data(), lane % 32, lane / 32);
            assert(syncs == 2 + 2 * tiles);
            all_lanes.arrive_and_wait();
            if (lane == 0) {
                same(out_a, out_b, "record", id);
                same(dump(a), dump(b), "header", id);
                for (uint k = 0; k < 6; ++k) assert(dump(a)[12 + k] == (x.p.n00 & 2 ? 100 + k : 0));
            }
            ++id;
        }
    });
    for (auto &t : pool) t.join();
    printf("CPU: %zu passes, all prefixes, records, headers and barrier counts match expectations\n", cases.size());
    return 0;
}
int main() { return suite(); }
"""

METAL = r"""
#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#include <dispatch/dispatch.h>
// The bridge's type and, as it is C and this is C++, its counters' add.
typedef unsigned long long u64;
#define atomic_fetch_add(at, n) __c11_atomic_fetch_add(at, n, __ATOMIC_SEQ_CST)
static id<MTLDevice> device;
static int pull_repeats() { return TEST_UNITS ? 2 : 0; }
static MTLCompileOptions *mesh_n00_options() {
    if (!TEST_N00) return nil;
    MTLCompileOptions *co = [MTLCompileOptions new];
    co.preprocessorMacros = @{@"MESH_N00": @1};
    return co;
}
@HOST@
static id<MTLBuffer> buffer(const void *src, size_t size) {
    id<MTLBuffer> b = [device newBufferWithBytes:src length:size options:MTLResourceStorageModeShared];
    if (!b) { fprintf(stderr, "Metal buffer allocation failed\n"); exit(1); }
    return b;
}
static id<MTLBuffer> words(const Words &v) { return buffer(v.data(), v.size() * sizeof(uint)); }
int run(std::vector<Input> &cases) {
    device = MTLCreateSystemDefaultDevice();
    if (!device) { fprintf(stderr, "No Metal device\n"); return 1; }
    setenv("VICTORY_METAL_PULL_SCAN32", "1", 1);
    id<MTLComputePipelineState> stock = pull_prep_pipeline(0);
    id<MTLComputePipelineState> scan = pull_prep_pipeline(1);
    if (!stock || !scan || stock == scan) {
        fprintf(stderr, "Need two distinct working pipelines, no fallback\n");
        return 1;
    }
    id<MTLCommandQueue> queue = [device newCommandQueue];
    uint index = 0;
    for (auto &x : cases) @autoreleasepool {
        id<MTLBuffer> args = words(x.args), ring = words(x.ring);
        if (!args.gpuAddress) { fprintf(stderr, "No GPU address for arguments\n"); return 1; }
        x.bind(args.gpuAddress);
        id<MTLBuffer> jobs = buffer(x.jobs.data(), x.jobs.size() * sizeof(PullJob));
        Words records[2], headers[2];
        for (int h = 0; h < 2; ++h) {
            id<MTLBuffer> out = words(x.out), head = words(x.header);
            id<MTLCommandBuffer> cb = [queue commandBuffer];
            id<MTLComputeCommandEncoder> enc = [cb computeCommandEncoder];
            if (!enc) { fprintf(stderr, "No compute encoder\n"); return 1; }
            [enc setComputePipelineState:(h ? scan : stock)];
            [enc setBuffer:jobs offset:0 atIndex:0];
            [enc setBuffer:out offset:0 atIndex:1];
            [enc setBuffer:head offset:0 atIndex:2];
            [enc setBytes:&x.p length:sizeof(x.p) atIndex:3];
            [enc setBuffer:ring offset:0 atIndex:4];
            [enc useResource:args usage:MTLResourceUsageRead];
            [enc dispatchThreadgroups:MTLSizeMake(1,1,1) threadsPerThreadgroup:MTLSizeMake(64,1,1)];
            [enc endEncoding];
            [cb commit];
            [cb waitUntilCompleted];
            if (cb.status != MTLCommandBufferStatusCompleted) {
                fprintf(stderr, "case %u failed: %s\n", index, cb.error.localizedDescription.UTF8String ?: "?");
                return 1;
            }
            auto data = static_cast<const uint *>(out.contents);
            records[h].assign(data, data + x.out.size());
            data = static_cast<const uint *>(head.contents);
            headers[h].assign(data, data + x.header.size());
            const auto &v = headers[h];
            if (v[3] + v[4] + v[6] != x.p.jobs) { fprintf(stderr, "Missing draws\n"); return 1; }
            for (uint k = 0; k < 6; ++k)
                if (v[12 + k] != (x.p.n00 & 2 ? 100 + k : 0)) { fprintf(stderr, "case %u: cell %u is %u\n", index, k, v[12 + k]); return 1; }
        }
        same(records[0], records[1], "record", index);
        same(headers[0], headers[1], "header", index++);
    }
    printf("Metal %s: %zu passes, records and headers match\n", device.name.UTF8String, cases.size());
    return 0;
}
int main() { @autoreleasepool { return suite(); } }
"""

def generate(bridge, metal):
    # Get both the MSL declarations for CPU inputs and the original source for Metal.
    source = bridge.split("static const char *PULL_SOURCE =\n", 1)[1]
    strings, factory = source.split("static int pull_repeats(void);", 1)
    factory = factory.split("// VICTORY_METAL_PULL_MERGE", 1)[0]
    msl = "".join(ast.literal_eval(s.strip().rstrip(";")) for s in strings.splitlines()
                  if s.strip().startswith('"'))
    structs = msl[msl.index("struct PullJob "):msl.index("struct PullHead ")]
    common = COMMON.replace("struct Input {", structs + "struct Input {")
    if metal:
        host = "static const char *PULL_SOURCE =\n" + strings + factory
        return common + METAL.replace("@HOST@", host)
    body = msl[msl.index("static uint groups_of"):msl.index("struct PullRun")]
    body = re.sub(r"\[\[.*?\]\]", "", body)
    # Observe the exact wide prefix, even when both implementations reject a draw.
    site = "if (!has) continue;"
    if body.count(site) != 1:
        raise ValueError("unexpected pull_prep loop")
    body = body.replace(site, "assert(end == (has ? expect_end[i] : expect_end.back()));\n" + site)
    defs = msl[msl.index("struct PullHead "):msl.index("static uint groups_of")]
    kernels = (defs + "namespace stock {\n" + body + "}\n#define PULL_SCAN32 1\n"
               "namespace scan {\n" + body + "}\n#undef PULL_SCAN32\n")
    return common + CPU.replace("@KERNELS@", kernels)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--metal", action="store_true", help="require macOS and a 32-lane Metal device")
    args = parser.parse_args()
    if args.metal and sys.platform != "darwin":
        parser.error("--metal needs macOS")
    with tempfile.TemporaryDirectory() as d:
        path = Path(d) / ("test.mm" if args.metal else "test.cpp")
        path.write_text(generate(BRIDGE.read_text(), args.metal))
        binary = Path(d) / "test"
        for n00 in (0, 1):
            for units in (0, 1):
                print(f"MESH_N00={n00} PULL_UNITS={units}", flush=True)
                if args.metal:
                    command = ["xcrun", "clang++", "-std=c++17", "-fobjc-arc", "-fblocks",
                               "-framework", "Metal", "-framework", "Foundation",
                               f"-DTEST_N00={n00}", f"-DTEST_UNITS={units}"]
                else:
                    command = [os.environ.get("CXX", "c++"), "-std=c++20", "-pthread"]
                    if n00:
                        command.append("-DMESH_N00")
                    if units:
                        command.append("-DPULL_UNITS")
                subprocess.run(command + ["-O2", str(path), "-o", str(binary)], check=True)
                subprocess.run([str(binary)], check=True, timeout=180)


if __name__ == "__main__":
    main()
