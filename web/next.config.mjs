export default {async rewrites(){return[{source:"/api/:p*",destination:`${process.env.API_URL??"http://localhost:3000"}/:p*`}]}}
