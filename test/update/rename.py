import re,random,glob,os,json,sys
random.seed(5);src,dst=sys.argv[1:];os.makedirs(dst,exist_ok=True);m={}
A='abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNOPQRSTUVWXYZ0123456789'
def f(x):
    c=x.group(1)
    if c not in m:m[c]=random.choice(A[:50])+''.join(random.choice(A) for _ in range(11))+'-'
    return '.'+m[c]
for p in glob.glob(src+'/*.css'):
    t=open(p,errors='ignore').read()
    t=re.sub(r'\.([A-Za-z_][\w-]{10,11}-)(?![\w-])',f,t)
    parts=t.split('}');o=[]
    for r in parts:
        z=random.random()
        if z<.02 and r.count('{')==1 and '@' not in r: continue
        if z>.98 and r.count('{')==1 and '@' not in r: r+=';outline:0'
        o.append(r)
    open(dst+'/'+os.path.basename(p),'w').write('}'.join(o))
json.dump(m,open(dst+'/../../gold.json','w'))
