"""End-to-end Cortex-M3 execution using an external QEMU test server."""
from advanced import Board,ROOT
import os,subprocess,socket,time,signal,sys
signal.alarm(35)
with socket.socket() as sock:
    sock.bind(('127.0.0.1',0))
    endpoint='127.0.0.1:'+str(sock.getsockname()[1])
fw=ROOT/'emulated.elf'
q=subprocess.Popen([os.environ.get('QEMU','qemu-system-arm'),'-M','mps2-an385','-display','none','-S','-kernel',str(fw),'-gdb','tcp:'+endpoint])
b=Board.__new__(Board)
b.proc=subprocess.Popen(sys.argv[1:],stdin=subprocess.PIPE,stdout=subprocess.PIPE)
b.seq=0
b.trace=[]
try:
    time.sleep(.4)
    assert q.poll() is None
    b.ask('initialize')
    b.send('attach',loadOnAttach=False,program=str(fw),target=endpoint,sourceFileMap={'/fixture':str(ROOT)},memoryRegions=[dict(kind='flash',start='0',length='0x40000'),dict(kind='ram',start='0x20000000',length='0x10000')])
    b.recv('initialized')
    def lines(*ns):
        result=b.ask('setBreakpoints',source={'path':str(ROOT/'emulated.c')},breakpoints=[dict(line=n) for n in ns])['breakpoints']
        assert all(bp['verified'] for bp in result),result
    repeat = os.getenv('M3_REPEAT') == '1'
    lines(9 if repeat else 16,12)
    b.ask('configurationDone');b.recv();b.recv('stopped')
    def check(pc,count):
        regs=b.ask('stackTrace')['stackFrames']
        val=int(b.ev('counter')['result'],0)
        print('PC',regs[0]['instructionPointerReference'],'counter',val,'stack',[r['name'] for r in regs],flush=True)
        assert int(regs[0]['instructionPointerReference'],16)==pc and val==count
        return regs
    def go(cmd,**kwargs):
        b.ask(cmd,**kwargs);b.recv('continued');b.recv('stopped')
    check(0x100,0)
    if repeat:
        go('continue');check(0x128,0)
        go('continue');check(0x128,1)
        go('stepOut');check(0x118,2)
    else:
        go('continue');check(0x110,0)
        go('next');check(0x114,1)
        go('stepIn',granularity='instruction');assert len(check(0x128,1))>=2
        go('stepOut');check(0x118,2)
    go('continue')
    frames=check(0x120,2)
    desc=b.ask('exceptionInfo',threadId=1)['description']
    print(desc)
    assert 'UNDEFINSTR' in desc and 'FORCED' in desc
    assert int(frames[1]['instructionPointerReference'],16)==0x118
    b.ask('disconnect');b.recv('terminated')
    print('PASS MPS2-AN385 Cortex-M3')
finally:
    for proc in (b.proc,q):
        if proc.poll() is None:proc.terminate()
        proc.wait(timeout=3)
