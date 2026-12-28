"""Linux integration. Run with the adapter command as arguments. Uses real GDB/MI."""
import json, os, signal, socket, subprocess, sys, tempfile, time
from pathlib import Path

ROOT = Path(__file__).resolve().parent
M3 = ROOT.parents[1]/'croft-cortex-m3-debug'/'tests'
signal.alarm(90)

class Client:
    def __init__(self):
        self.p = subprocess.Popen(sys.argv[1:], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.seq = 0
        self.events = []

    def read(self):
        line = self.p.stdout.readline()
        assert line.startswith(b'Content-Length:'), line
        assert self.p.stdout.readline() == b'\r\n'
        return json.loads(self.p.stdout.read(int(line.split(b':')[1])))

    def ask(self, cmd, **args):
        self.seq += 1
        buf = json.dumps(dict(seq=self.seq, type='request', command=cmd, arguments=args)).encode()
        self.p.stdin.write(b'Content-Length: %d\r\n\r\n'%len(buf)+buf)
        self.p.stdin.flush()
        while True:
            r = self.read()
            if r['type'] == 'event':
                self.events.append(r)
                continue
            assert r['request_seq'] == self.seq and r['success'], r
            return r.get('body', {})

    def ask_err(self, cmd, **args):
        """Send a request the adapter must reject; return the error message."""
        self.seq += 1
        buf = json.dumps(dict(seq=self.seq, type='request', command=cmd, arguments=args)).encode()
        self.p.stdin.write(b'Content-Length: %d\r\n\r\n'%len(buf)+buf)
        self.p.stdin.flush()
        while True:
            r = self.read()
            if r['type'] == 'event':
                self.events.append(r)
                continue
            assert r['request_seq'] == self.seq and not r['success'], r
            return r.get('message', '')

    def wait(self, name):
        while True:
            r = self.events.pop(0) if self.events else self.read()
            if r['event'] == name:
                return r['body']
            if r['event'] == 'output' and os.getenv('TRACE'):
                print(r['body']['output'], end='', flush=True)
            assert r['event'] != 'terminated', r

def run(kind, tmp):
    arm = kind == 'arm'
    local = kind == 'local'
    program = tmp/'test program'
    src = M3/'emulated.c' if arm else ROOT/'native.c'
    with socket.socket() as s:
        s.bind(('127.0.0.1', 0))
        port = str(s.getsockname()[1])
    target = '127.0.0.1:'+port
    server = None
    if arm:
        subprocess.run(['arm-none-eabi-gcc','-mcpu=cortex-m3','-mthumb','-fno-use-linker-plugin','-g','-O0','-nostdlib',
                        '-T',str(M3/'emulated.ld'),str(src),'-o',str(program)],check=True)
        cmd = ['qemu-system-arm','-M','mps2-an385','-display','none','-S','-kernel',str(program),'-gdb','tcp:'+target]
    else:
        flags = [] if local else ['-nostdlib','-Wl,-e,main']
        subprocess.run(['gcc','-g','-O0','-no-pie',*flags,str(src),'-o',str(program)],check=True)
        cmd = ['qemu-x86_64','-g',port,str(program)]
    c = Client()
    try:
        if not local:
            server = subprocess.Popen(cmd)
            time.sleep(.4)
            assert server.poll() is None
        c.ask('initialize')
        if local:
            c.ask('launch',type='gdb',program=str(program),stopOnEntry=True,args=['two words'])
        else:
            c.ask('attach',type='arm-none-eabi-gdb' if arm else 'gdb',program=str(program),target=target)
        c.wait('initialized')
        line = next(i for i,s in enumerate(src.read_text().splitlines(),1) if 'counter++' in s)
        bp = c.ask('setBreakpoints',source={'path':str(src)},breakpoints=[{'line':line}])['breakpoints'][0]
        assert bp['verified'] and bp['source']['path'] == str(src), bp
        c.ask('setExceptionBreakpoints', filters=[])
        c.ask('configurationDone')
        t = c.wait('stopped')['threadId']
        assert c.ask('threads')['threads']
        c.ask('continue',threadId=t)
        assert c.wait('stopped')['reason']=='breakpoint'
        f = c.ask('stackTrace',threadId=t)['stackFrames'][0]
        assert f['name']=='tick', f
        scopes = c.ask('scopes',frameId=f['id'])['scopes']
        for scope in scopes:
            v = c.ask('variables',variablesReference=scope['variablesReference'])
            if scope['name']=='Registers':
                assert v['variables']
        addr = f['instructionPointerReference']
        assert c.ask('readMemory',memoryReference=addr,count=4)['data']
        assert c.ask('disassemble',memoryReference=addr,instructionCount=2)['instructions']
        assert c.ask('evaluate',expression='counter',frameId=f['id'])['result']=='0'
        c.ask('next',threadId=t)
        c.wait('stopped')
        assert c.ask('evaluate',expression='counter')['result']=='1'
        assert c.ask('evaluate',expression='/gdb info registers',context='repl')['result']==''
        # 直接输入 GDB 指令同样交给真实 GDB，普通表达式仍走表达式求值。
        assert c.ask('evaluate',expression='p/x $pc',context='repl')['result']==''
        assert c.ask('evaluate',expression='counter',context='repl')['result']=='1'
        c.ask('setBreakpoints',source={'path':str(src)},breakpoints=[])
        fbp=c.ask('setFunctionBreakpoints',breakpoints=[dict(name='tick',condition='counter == 1')])
        assert fbp['breakpoints'][0]['verified'],fbp
        c.ask('continue',threadId=t)
        assert c.wait('stopped')['reason']=='breakpoint'
        assert c.ask('evaluate',expression='counter')['result']=='1'
        c.ask('setFunctionBreakpoints',breakpoints=[])
        if arm or local or os.getenv('TEST_REMOTE_INTERRUPT'):
            c.ask('continue',threadId=t)
            c.wait('continued')
            time.sleep(.1)
            c.ask('pause',threadId=t)
            c.wait('stopped')
        c.ask('disconnect')
        c.wait('terminated')
        assert c.p.wait(timeout=3)==0
        print('PASS',kind,flush=True)
    finally:
        for p in [c.p,server]:
            if p and p.poll() is None:
                p.terminate()
                p.wait(timeout=5)

def local_extras(tmp):
    """额外真实 GDB 覆盖：stopOnEntry=false、条件/命中次数断点、日志断点与
    命中次数拒绝、stepIn/指令粒度 next/stepOut、GDB 控制台指令（/gdb 与直接
    输入）、shell/python/source 危险命令拒绝、断开日志刷新与内存/反汇编边界。"""
    src = ROOT/'native.c'
    program = tmp/'native extras'
    subprocess.run(['gcc','-g','-O0','-no-pie',str(src),'-o',str(program)],check=True)
    c = Client()
    try:
        c.ask('initialize')
        c.ask('launch', type='gdb', program=str(program), stopOnEntry=False)
        c.wait('initialized')
        line = next(i for i,s in enumerate(src.read_text().splitlines(),1) if 'counter++' in s)
        fbp = c.ask('setFunctionBreakpoints', breakpoints=[dict(name='tick')])['breakpoints'][0]
        assert fbp['verified'], fbp
        c.ask('configurationDone')
        stopped = c.wait('stopped')
        assert stopped['reason'] == 'breakpoint', stopped
        t = stopped['threadId']
        f = c.ask('stackTrace', threadId=t)['stackFrames'][0]
        assert f['name'] == 'tick', f
        assert c.ask('evaluate', expression='counter')['result'] == '0'

        # 清除函数断点；条件源码断点只在 counter == 5 时停。
        c.ask('setFunctionBreakpoints', breakpoints=[])
        bp = c.ask('setBreakpoints', source={'path': str(src)},
                   breakpoints=[{'line': line, 'condition': 'counter == 5'}])['breakpoints'][0]
        assert bp['verified'] and bp['source']['path'] == str(src), bp
        c.ask('continue', threadId=t)
        assert c.wait('stopped')['reason'] == 'breakpoint'
        assert c.ask('evaluate', expression='counter')['result'] == '5'

        # 命中次数：忽略前 1 次，第 2 次命中时 counter 进到 7。
        bp = c.ask('setBreakpoints', source={'path': str(src)},
                   breakpoints=[{'line': line, 'hitCondition': '2'}])['breakpoints'][0]
        assert bp['verified'], bp
        c.ask('continue', threadId=t)
        assert c.wait('stopped')['reason'] == 'breakpoint'
        assert c.ask('evaluate', expression='counter')['result'] == '7'

        # 日志断点与非正整数命中次数逐项拒绝；verified:false 报告仍需带
        # source.path，前端才能把该行标为未验证而非丢弃报告。
        bp = c.ask('setBreakpoints', source={'path': str(src)},
                   breakpoints=[{'line': line, 'logMessage': 'hit'}])['breakpoints'][0]
        assert not bp['verified'] and 'logpoints unsupported' in bp['message'], bp
        assert bp['source']['path'] == str(src), bp
        bp = c.ask('setBreakpoints', source={'path': str(src)},
                   breakpoints=[{'line': line, 'hitCondition': '0'}])['breakpoints'][0]
        assert not bp['verified'] and 'positive hit count' in bp['message'], bp
        assert bp['source']['path'] == str(src), bp

        # 函数断点命中后测试 stepIn、指令粒度 next 和 stepOut 回到 main。
        fbp = c.ask('setFunctionBreakpoints', breakpoints=[dict(name='tick')])['breakpoints'][0]
        assert fbp['verified'], fbp
        c.ask('continue', threadId=t)
        assert c.wait('stopped')['reason'] == 'breakpoint'
        c.ask('stepIn', threadId=t)
        c.wait('stopped')
        c.ask('next', threadId=t, granularity='instruction')
        c.wait('stopped')
        c.ask('stepOut', threadId=t)
        c.wait('stopped')
        frames = c.ask('stackTrace', threadId=t)['stackFrames']
        assert frames[0]['name'] == 'main', frames[0]

        # /gdb 与直接输入的调试类 GDB 指令交给真实 GDB；逃逸到本机
        # shell/脚本解释器的命令仍拒绝且不发给 GDB。
        for command in [
            '/gdb info registers', '/gdb bt', '/gdb info breakpoints',
            '/gdb info threads', '/gdb show version', '/gdb info locals',
            '/gdb info args', '/gdb x/12i $pc', '/gdb x/4i $pc',
            'p/x counter', 'info threads', 'x/2i $pc',
        ]:
            assert c.ask('evaluate', expression=command, context='repl')['result'] == '', command
        for denied in [
            '/gdb shell true', '/gdb python print(1)', '/gdb py print(1)',
            '/gdb source /tmp/x.gdb', '/gdb so /tmp/x.gdb',
            '/gdb eval shell true', '/gdb ev shell true',
            'shell true', 'python print(1)', 'source /tmp/x.gdb',
            'eval shell true', '!true',
        ]:
            msg = c.ask_err('evaluate', expression=denied, context='repl')
            assert 'not allowed' in msg, (denied, msg)
        msg = c.ask_err('evaluate', expression='/gdb monitor reset', context='repl')
        assert 'not supported' in msg, msg
        msg = c.ask_err('evaluate', expression='monitor reset', context='repl')
        assert 'GDB command failed' in msg and 'not supported' in msg, msg

        # readMemory / disassemble 边界。
        addr = frames[0]['instructionPointerReference']
        assert c.ask('readMemory', memoryReference=addr, count=4)['data']
        for count in (0, 4097):
            msg = c.ask_err('readMemory', memoryReference=addr, count=count)
            assert 'read limit' in msg, (count, msg)
        for count in (0, 257):
            msg = c.ask_err('disassemble', memoryReference=addr, instructionCount=count)
            assert 'expected forward disassembly' in msg, (count, msg)

        c.ask('disconnect')
        # 断开阶段的 -gdb-exit 日志在 disconnect 响应前刷给客户端。
        assert any(
            e.get('event') == 'output'
            and e['body'].get('category') == 'gdb'
            and e['body'].get('output') == '[gdb] quit\n'
            for e in c.events
        ), c.events[-5:]
        c.wait('terminated')
        assert c.p.wait(timeout=3) == 0
        print('PASS local extras', flush=True)
    finally:
        if c.p.poll() is None:
            c.p.terminate()
            c.p.wait(timeout=5)


def local_exit_output(tmp):
    """退出前输出排空：程序突发写入 5000 行（约 415KB，超过 sync_channel(64)
    的 256KB 缓冲）并以标记行结尾，适配器必须在 exited 事件之前完整转发
    stdout，且之后不再出现 stdout 事件。"""
    src = tmp/'burst.c'
    program = tmp/'burst output'
    src.write_text(
        '#include <stdio.h>\n'
        'int main(void) {\n'
        '    for (int i = 0; i < 5000; ++i)\n'
        '        printf("burst %03d 0123456789abcdefghijklmnopqrstuvwxyz0123456789abcdefghijklmnopqrstuvwxyz\\n", i);\n'
        '    printf("payload-end-marker\\n");\n'
        '    return 0;\n'
        '}\n'
    )
    subprocess.run(['gcc', '-g', '-O0', '-no-pie', str(src), '-o', str(program)], check=True)
    c = Client()
    try:
        c.ask('initialize')
        c.ask('launch', type='gdb', program=str(program), stopOnEntry=False)
        c.wait('initialized')
        c.ask('configurationDone')
        out = []
        exited = None
        while exited is None:
            r = c.events.pop(0) if c.events else c.read()
            if r['event'] == 'output' and r['body'].get('category') == 'stdout':
                out.append(r['body']['output'])
            elif r['event'] == 'exited':
                exited = r['body']
        text = ''.join(out)
        bursts = text.count('burst ')
        assert bursts == 5000, f'expected 5000 burst lines before exited, got {bursts}'
        assert 'payload-end-marker' in text, 'tail marker missing before exited'
        assert exited.get('exitCode') == 0, exited
        # exited 之后不应再出现 stdout；整个输出必须在发 exited 前排空。
        while True:
            r = c.events.pop(0) if c.events else c.read()
            if r['event'] == 'output':
                assert r['body'].get('category') != 'stdout', 'stdout after exited'
            elif r['event'] == 'terminated':
                break
        assert c.p.wait(timeout=3) == 0
        print('PASS local exit output drain', flush=True)
    finally:
        if c.p.poll() is None:
            c.p.terminate()
            c.p.wait(timeout=5)


with tempfile.TemporaryDirectory() as d:
    modes = os.environ.get('MODES','arm x86').split()
    for mode in modes:
        run(mode,Path(d))
    if 'local' in modes:
        local_extras(Path(d))
        local_exit_output(Path(d))
