const $=s=>document.querySelector(s),all=s=>[...document.querySelectorAll(s)]
let palette=0
const colors=[['Сумерки',0,'#ff8f89,#9377ff,#76f0d3'],['Иней',60,'#8f58df,#bfdafa'],['Янтарь',-48,'#ec446e,#ffc85a'],['Глубина',157,'#1468ba,#74f0ce']]
all('.swatches').forEach(box=>colors.forEach(([name,hue,stops],i)=>{
const b=document.createElement('button');b.title=name;b.setAttribute('aria-label',name);b.style.background='linear-gradient(45deg,'+stops+')';box.append(b)
b.onclick=()=>{palette=i;$('#paletteName').textContent=name;$('.visual img').style.filter='hue-rotate('+hue+'deg)';all('.swatches').forEach(g=>[...g.children].forEach((c,j)=>c.setAttribute('aria-pressed',String(i===j))))}
}))
$('.swatches button').click()
let bars=''
for(let i=0;i<192;i++){const h=3+(Math.sin(i*.096)**4*36+Math.cos(i*.195)**6*15+6)*(.25+.75*Math.sin(i*875)**2);bars+='<rect x="'+5*i+'" y="'+(30-h/2)+'" width="2.5" height="'+h+'" rx="1"/>'}
$('.wave').style.setProperty('--wave','url("data:image/svg+xml,'+encodeURIComponent('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 60" preserveAspectRatio="none">'+bars+'</svg>')+'")')
function tabs(id,fn){let bs=all(id+' .tabs button');if(!bs.length)bs=all(id+' button');bs.forEach((b,i)=>b.onclick=()=>{bs.forEach(k=>k.classList.toggle('on',k===b));fn(i)});bs.find(b=>b.classList.contains('on')).click()}
$('#time').oninput=()=>{let t=+$('#time').value;$('#ms').textContent=t+' мс';$('#moment').textContent=t<180?'Первый удар':t<280?'Навстречу':t===280?'Встреча следов':'После встречи';const path=$('#curve path');all('#curve circle').forEach((c,i)=>{let x=i?1-(t-180)/380:t/380;let p=path.getPointAtLength(path.getTotalLength()*x);c.style.opacity=x<0||x>1?0:1;c.setAttribute('cx',p.x);c.setAttribute('cy',p.y);c.setAttribute('r',t===280?14:9)})}
$('#time').oninput()
fetch('measurements.csv').then(r=>r.text()).then(txt=>{
const rows=txt.trim().split(/\r?\n/).slice(1).map(l=>l.split(','))
let current=2
function graph(){
const cut=current===2&&$('#trim').checked,data=rows.filter(r=>r[0]==='ABC'[current]&&(!cut||+r[1]<10500))
$('#trimLabel').style.display=current===2?'block':'none'
const vals=[4,2].map((col,i)=>{let a=data.map(r=>+r[col]),lo=Math.min(...a),hi=Math.max(...a);all('.chart path')[i].setAttribute('d',a.map((v,j)=>(j?'L':'M')+(j/(a.length-1)*1000)+','+(181-172*(v-lo)/(hi-lo))).join(' '));let mean=a.reduce((s,x)=>s+x,0)/a.length;return a.map(x=>x-mean)})
let dot=(a,b)=>a.reduce((s,x,i)=>s+x*b[i],0),[a,b]=vals,r=dot(a,b)/Math.sqrt(dot(a,a)*dot(b,b));$('#coef').textContent='r = '+(Math.abs(r)<.005?0:r).toFixed(2).replace('.',',')
$('#from').textContent=data[0][1]/1000+' с';$('#to').textContent=(+data.at(-1)[1]+50)/1000+' с'
$('#insight').textContent=['Жёлтая область изгибается, пока общая яркость почти не меняется.','В двух фрагментах с уровнем около −10 дБ яркость меняется с 64 до 95.','Тихий финал заметно меняет результат.', 'Без финала линейная связь почти исчезла.'][cut?3:current]+' Линии приведены к отдельным шкалам. r — корреляция Пирсона.'
}
tabs('#tracks',i=>{current=i;graph()});$('#trim').onchange=graph
})
const platforms=[['DLL и живые обои','Windows 11 может передать звук выбранного дерева процессов. Название и обложка приходят отдельно. Музыку и рекламу внутри одного приложения такой захват не разделит.'],['Kotlin и нативный слой','В своём плеере берём звук до смешивания. Для стороннего приложения нужны разрешение пользователя и поддержка захвата проигрывателем.'],['WebAssembly и WebGPU','Хост передаёт звук своего плеера через Web Audio. Прозрачный canvas можно наложить на сайт. Для внешнего источника действуют ограничения браузера.'],['Независимый выход','Проектор получает отдельный вид и свою поправку задержки. Если на нём картинка появляется позже, воспроизведение нужно калибровать по реальному показу.']]
tabs('#platforms',i=>{$('#platforms h3').textContent=platforms[i][0];$('#platforms p').textContent=platforms[i][1];$('#platforms .link').dataset.doc=i<2?'04-platforms.md':'06-library.md'})
let res=2
function calc(){let s=+$('#factor').value/100,w=1920*(2**res)*s,h=1080*(2**res)*s;$('#ratio').textContent=Math.round(s*100)+'%';$('#calc').innerHTML=[Math.round(w)+' × '+Math.round(h),(w*h/1e6).toFixed(2)+' Мп',(w*h/262144).toFixed(2)+' МиБ'].map((n,i)=>'<div>'+n+'<small>'+['Сетка материала','Пиксели за кадр','Одна запись RGBA8'][i]+'</small></div>').join('');$('#cost').textContent=s<1?'Предпросмотр. Увеличение до экрана может размыть тонкие детали.':s>1?'Сверхвыборка. Перед показом изображение уменьшается до размера экрана.':'Нативный вывод. Каждый пиксель экрана получает собственную выборку.'}
tabs('#resolution',i=>{res=i;calc()});$('#factor').oninput=calc;$('#reset').onclick=()=>{$('#factor').value=100;calc()}
const names=['Записи и измерения','Восприятие','Художественная концепция','Источники музыки','Аудиоанализ','Контракт библиотеки','Настройки','Движение и свет','Производительность','План разработки','Журнал решений','Разрешение и масштаб']
const docs=['recordings','evidence','direction','platforms','audio','library','configuration','motion-render','performance','handoff','decisions','resolution']
$('#docs').innerHTML=docs.map((d,i)=>{let n=String(i+1).padStart(2,'0');return '<button data-doc="'+n+'-'+d+'.md">'+n+'　'+names[i]+'<span>↗</span></button>'}).join('')
const reader=$('#reader')
let revision=0
async function show(file){
const rev=++revision;const article=$('#reader article');article.textContent='Загрузка…';if(!reader.open)reader.showModal()
try{const r=await fetch(file);if(!r.ok)throw Error();const html=marked.parse(await r.text());if(rev!==revision)return;article.innerHTML=html;all('#reader a').forEach(a=>{if(a.host!==location.host){a.target='_blank';a.rel='noopener'}});reader.scrollTop=0}catch{article.textContent='Не удалось загрузить раздел.'}
}
document.addEventListener('click',e=>{const a=e.target.closest('[data-doc],a[href$=".md"]');if(a){e.preventDefault();show(a.dataset.doc||a.getAttribute('href'))}})
$('#index').onclick=()=>show('README.md')
all('dialog').forEach(d=>{d.querySelector('.close').onclick=()=>d.close();d.onclick=e=>{if(e.target===d&&(!d.getBoundingClientRect().toJSON||e.clientX<d.getBoundingClientRect().left||e.clientX>d.getBoundingClientRect().right||e.clientY<d.getBoundingClientRect().top||e.clientY>d.getBoundingClientRect().bottom))d.close()}})
