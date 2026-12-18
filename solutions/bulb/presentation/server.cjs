const http=require('node:http'),fs=require('node:fs'),path=require('node:path');
const root=path.dirname(__dirname),files=new Map();
for(const f of fs.readdirSync(__dirname))if(/\.(html|js|css|woff2|txt)$/.test(f))files.set('/'+f,path.join(__dirname,f));
for(const f of fs.readdirSync(root))if(/^(README|\d\d-[a-z-]+)\.md$|^(measurements\.csv|concept\.png|Bulb-spec-0\.2\.zip)$/.test(f))files.set('/'+f,path.join(root,f));
const types={html:'text/html; charset=utf-8',js:'application/javascript',css:'text/css',png:'image/png',woff2:'font/woff2',md:'text/plain; charset=utf-8',csv:'text/csv',zip:'application/zip'};
http.createServer((req,res)=>{
const request=req.url.split('?')[0],file=files.get(request==='/'?'/index.html':request);
if(!file){res.writeHead(404);res.end();return}
res.setHeader('Content-Type',types[file.split('.').pop()]||'text/plain');
res.setHeader('X-Content-Type-Options','nosniff');
fs.createReadStream(file).on('error',()=>res.destroy()).pipe(res)
}).listen(4176,'127.0.0.1')
