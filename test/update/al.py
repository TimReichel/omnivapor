import re,glob,json,sys,collections,random,os
C=re.compile(r'\.(-?[A-Za-z_][\w-]*)')
def hashed(n): return (n.endswith('-') and 12<=len(n)<=14) or (19<=len(n)<=24 and sum(c.isupper() for c in n)>=3 and sum(c.islower() for c in n)>=3)
def rules(css,mode):
    css=re.sub(r'/\*.*?\*/','',css,flags=re.S);out=[];ctx=[];buf=[];decl=[]
    for ch in re.split(r'([{};])',css):
        if ch=='{':
            ctx.append((re.sub(r'\s+',' ',''.join(buf).strip()),[]));buf=[]
        elif ch in';}':
            t=''.join(buf).strip();buf=[]
            if t and ctx: ctx[-1][1].append(t)
            if ch=='}' and ctx:
                s,d=ctx.pop()
                if d: out.append((s,d))
        else: buf.append(ch)
    res=[]
    for s,d in out:
        if s.startswith('@') and not s.startswith('@keyframes'): continue
        cl=[c for c in C.findall(s) if hashed(c)]
        sk=re.sub(r'\s*([>+~,])\s*',r'\1',C.sub(lambda m:'.?' if hashed(m[1]) else m[0],s))
        if mode=='voll': b='|'.join(sorted(re.sub(r'\s+','',x) for x in d))
        else: b='|'.join(sorted({re.sub(r'^-(webkit|moz|ms)-','',x.split(':')[0].strip()).split('-')[0] for x in d}))
        res.append((sk+'{'+b,cl))
    return res
def seq(b,mode):
    s=[]
    for f in sorted(glob.glob(f'/tmp/ui/{b}/css/*.css')): s+=rules(open(f,errors='ignore').read(),mode)+[('#'+f+b,[])]
    return s
def match(a,b,k):
    votes=collections.defaultdict(collections.Counter)
    def idx(s):
        d=collections.defaultdict(list)
        for i in range(len(s)-k+1): d[tuple(x[0] for x in s[i:i+k])].append(i)
        return d
    ia,ib=idx(a),idx(b);done=set();pairs=0
    for g,p in ia.items():
        q=ib.get(g)
        if len(p)!=1 or not q or len(q)!=1: continue
        i,j=p[0],q[0]
        if (i,j) in done: continue
        for d in(1,-1):
            x,y=(i,j) if d==1 else(i-1,j-1)
            while 0<=x<len(a) and 0<=y<len(b) and a[x][0]==b[y][0] and (x,y) not in done:
                done.add((x,y));pairs+=1
                for u,v in zip(a[x][1],b[y][1]): votes[u][v]+=1
                x+=d;y+=d
    back=collections.defaultdict(collections.Counter)
    for u,c in votes.items():
        for v,n in c.items(): back[v][u]+=n
    M={}
    for u,c in votes.items():
        (v,n),*r=c.most_common(2)
        if n<2*(r[0][1] if r else 0): continue
        bu,bn=back[v].most_common(1)[0]
        if bu==u: M[u]=v
    return M
if __name__=='__main__':
    T=json.load(open('/root/omnivapor/data/classmap.json'))['map']
    for x,y,truth in(('11255874','11362878',None),('11229305','11255874',T),('11162179','11229305',None)):
        for mode in('voll','grob'):
            A,B=seq(x,mode),seq(y,mode)
            ca={c for _,l in A for c in l};cb={c for _,l in B for c in l}
            for k in(1,2,4):
                M=match(A,B,k)
                if truth: tot=[c for c in ca if c in truth and truth[c] in cb];ok=sum(M.get(c)==truth[c] for c in tot);bad=sum(c in M and M[c]!=truth[c] for c in tot)
                else: tot=ca&cb;ok=sum(M.get(c)==c for c in tot);bad=sum(c in M and M[c]!=c for c in tot)
                print(x,y,mode,'k',k,'regeln',len(A),len(B),'pruefbar',len(tot),'richtig',ok,'falsch',bad,'gesamt',len(M))
